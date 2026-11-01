//! Consistent UTC timestamps for human-readable and JSON logs.
use tracing_subscriber::fmt::{format::Writer, time::FormatTime};

pub(super) struct UtcMillis;

impl FormatTime for UtcMillis {
    fn format_time(&self, writer: &mut Writer<'_>) -> std::fmt::Result {
        write!(
            writer,
            "{}",
            chrono::Utc::now().format("%Y-%m-%dT%H:%M:%S%.3fZ")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamp_is_utc_with_fixed_millisecond_precision() {
        let mut output = String::new();
        UtcMillis
            .format_time(&mut Writer::new(&mut output))
            .unwrap();
        assert_eq!(output.len(), 24);
        assert!(output.ends_with('Z'));
        assert_eq!(&output[19..20], ".");
        chrono::DateTime::parse_from_rfc3339(&output).unwrap();
    }
}
