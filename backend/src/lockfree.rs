//! Lock-free data structures optimized for high-frequency trading.
//!
//! This module provides cache-efficient, lock-free data structures designed
//! for ultra-low latency trading systems following Jane Street's performance standards.

use std::alloc::{alloc, dealloc, Layout};
use std::cell::UnsafeCell;
use std::mem::MaybeUninit;
use std::ptr;
use std::sync::atomic::{AtomicUsize, Ordering};

use crossbeam_utils::CachePadded;


/// Single-producer, single-consumer lock-free ring buffer optimized for trading data
///
/// This implementation uses:
/// - Cache-line padding to prevent false sharing
/// - Memory pre-allocation to avoid runtime allocations
/// - Power-of-2 size for fast modulo operations
/// - Acquire-release ordering for minimal overhead
pub struct SpscRingBuffer<T> {
    /// Capacity must be power of 2 for fast modulo
    capacity: usize,
    mask: usize,
    
    /// Producer-owned fields (cache-line aligned)
    producer: CachePadded<AtomicUsize>,
    producer_cache: CachePadded<UnsafeCell<usize>>,
    
    /// Consumer-owned fields (cache-line aligned)
    consumer: CachePadded<AtomicUsize>,
    consumer_cache: CachePadded<UnsafeCell<usize>>,
    
    /// Shared buffer
    buffer: *mut MaybeUninit<T>,
    
    /// Layout for deallocation
    layout: Layout,
}

unsafe impl<T: Send> Send for SpscRingBuffer<T> {}
unsafe impl<T: Send> Sync for SpscRingBuffer<T> {}

impl<T> SpscRingBuffer<T> {
    /// Create a new ring buffer with specified capacity (rounded up to power of 2)
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        assert!(capacity > 0, "Capacity must be greater than 0");
        
        // Round up to next power of 2
        let capacity = capacity.next_power_of_two();
        let mask = capacity - 1;
        
        // Allocate aligned buffer
        let layout = Layout::array::<MaybeUninit<T>>(capacity)
            .expect("Layout calculation failed");
        let buffer = unsafe { alloc(layout) as *mut MaybeUninit<T> };
        
        if buffer.is_null() {
            panic!("Failed to allocate buffer");
        }
        
        Self {
            capacity,
            mask,
            producer: CachePadded::new(AtomicUsize::new(0)),
            producer_cache: CachePadded::new(UnsafeCell::new(0)),
            consumer: CachePadded::new(AtomicUsize::new(0)),
            consumer_cache: CachePadded::new(UnsafeCell::new(0)),
            buffer,
            layout,
        }
    }
    
    /// Try to push an item, returns false if full
    #[inline]
    pub fn try_push(&self, value: T) -> bool {
        let producer_pos = self.producer.load(Ordering::Relaxed);
        let consumer_cache = unsafe { *self.consumer_cache.get() };
        
        if producer_pos - consumer_cache >= self.capacity {
            // Cache might be stale, reload
            let consumer_pos = self.consumer.load(Ordering::Acquire);
            unsafe { *self.consumer_cache.get() = consumer_pos; }
            
            if producer_pos - consumer_pos >= self.capacity {
                return false; // Buffer full
            }
        }
        
        unsafe {
            let slot = self.buffer.add(producer_pos & self.mask);
            ptr::write(slot, MaybeUninit::new(value));
        }
        
        self.producer.store(producer_pos + 1, Ordering::Release);
        true
    }
    
    /// Try to pop an item, returns None if empty
    #[inline]
    pub fn try_pop(&self) -> Option<T> {
        let consumer_pos = self.consumer.load(Ordering::Relaxed);
        let producer_cache = unsafe { *self.producer_cache.get() };
        
        if consumer_pos >= producer_cache {
            // Cache might be stale, reload
            let producer_pos = self.producer.load(Ordering::Acquire);
            unsafe { *self.producer_cache.get() = producer_pos; }
            
            if consumer_pos >= producer_pos {
                return None; // Buffer empty
            }
        }
        
        let value = unsafe {
            let slot = self.buffer.add(consumer_pos & self.mask);
            ptr::read(slot).assume_init()
        };
        
        self.consumer.store(consumer_pos + 1, Ordering::Release);
        Some(value)
    }
    
    /// Get current size (may be stale in concurrent context)
    #[inline]
    pub fn len(&self) -> usize {
        let producer = self.producer.load(Ordering::Acquire);
        let consumer = self.consumer.load(Ordering::Acquire);
        producer.saturating_sub(consumer)
    }
    
}

impl<T> Drop for SpscRingBuffer<T> {
    fn drop(&mut self) {
        // Clean up remaining items
        while self.try_pop().is_some() {}
        
        // Deallocate buffer
        unsafe {
            dealloc(self.buffer as *mut u8, self.layout);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::thread;
    
    #[test]
    fn test_spsc_ring_buffer() {
        let buffer = Arc::new(SpscRingBuffer::new(4));
        let buffer_clone = buffer.clone();
        
        // Producer thread
        let producer = thread::spawn(move || {
            for i in 0..10 {
                while !buffer_clone.try_push(i) {
                    thread::yield_now();
                }
            }
        });
        
        // Consumer thread
        let consumer = thread::spawn(move || {
            let mut sum = 0;
            for _ in 0..10 {
                loop {
                    if let Some(val) = buffer.try_pop() {
                        sum += val;
                        break;
                    }
                    thread::yield_now();
                }
            }
            sum
        });
        
        producer.join().unwrap();
        let sum = consumer.join().unwrap();
        assert_eq!(sum, 45); // Sum of 0..10
    }
}