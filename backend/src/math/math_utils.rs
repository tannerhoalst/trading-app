// src/math/indicators.rs
#[derive(Debug, Copy, Clone)]
struct Node<T> {
    min_val: T,
    min_idx: usize,
    max_val: T,
    max_idx: usize,
}

impl<T> Node<T>
where
    T: Copy,
{
    fn new(val: T, idx: usize) -> Self {
        Self {
            min_val: val,
            min_idx: idx,
            max_val: val,
            max_idx: idx,
        }
    }
}

#[derive(Debug, Clone)]
pub struct SegmentTree<T> {
    size: usize,
    tree: Vec<Node<T>>,
    min_default: T,
    max_default: T,
}

impl<T> SegmentTree<T>
where
    T: Copy + PartialOrd,
{
    pub fn new(n: usize, min_default: T, max_default: T) -> Self {
        let size = n.next_power_of_two();
        let tree = vec![
            Node {
                min_val: min_default,
                min_idx: 0,
                max_val: max_default,
                max_idx: 0,
            };
            2 * size
        ];
        Self {
            size,
            tree,
            min_default,
            max_default,
        }
    }

    pub fn update(&mut self, pos: usize, value: T) {
        let mut idx = self.size + pos;
        self.tree[idx] = Node::new(value, pos);
        idx /= 2;
        while idx >= 1 {
            self.tree[idx] = Self::combine(self.tree[2 * idx], self.tree[2 * idx + 1]);
            if idx == 1 {
                break;
            }
            idx /= 2;
        }
    }

    pub fn clear(&mut self, pos: usize) {
        let mut idx = self.size + pos;
        self.tree[idx] = Node {
            min_val: self.min_default,
            min_idx: pos,
            max_val: self.max_default,
            max_idx: pos,
        };
        idx /= 2;
        while idx >= 1 {
            self.tree[idx] = Self::combine(self.tree[2 * idx], self.tree[2 * idx + 1]);
            if idx == 1 {
                break;
            }
            idx /= 2;
        }
    }

    fn combine(left: Node<T>, right: Node<T>) -> Node<T> {
        let (min_val, min_idx) = if left.min_val <= right.min_val {
            (left.min_val, left.min_idx)
        } else {
            (right.min_val, right.min_idx)
        };
        let (max_val, max_idx) = if left.max_val >= right.max_val {
            (left.max_val, left.max_idx)
        } else {
            (right.max_val, right.max_idx)
        };
        Node {
            min_val,
            min_idx,
            max_val,
            max_idx,
        }
    }

    pub fn query_min(&self) -> (T, usize) {
        (self.tree[1].min_val, self.tree[1].min_idx)
    }

    pub fn query_max(&self) -> (T, usize) {
        (self.tree[1].max_val, self.tree[1].max_idx)
    }
}
