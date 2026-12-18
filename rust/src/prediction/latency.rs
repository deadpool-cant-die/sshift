use std::time::{Duration, Instant};

pub(super) struct Latency {
    sent: Option<Instant>,
    grace: Duration,
}

impl Default for Latency {
    fn default() -> Self {
        Self {
            sent: None,
            grace: Duration::from_secs(6),
        }
    }
}

impl Latency {
    pub(super) fn start(&mut self, now: Instant) {
        self.sent = Some(now);
    }

    pub(super) fn deadline(&self, now: Instant) -> Instant {
        now + self.grace
    }

    pub(super) fn acknowledge(&mut self, now: Instant) {
        if let Some(sent) = self.sent.take() {
            let sample = now.saturating_duration_since(sent).saturating_mul(2);
            self.grace = sample
                .max(self.grace * 3 / 4)
                .clamp(Duration::from_secs(5), Duration::from_secs(15));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn extreme_latency_is_capped_and_recovers_after_fast_echoes() {
        let mut latency = Latency::default();
        let now = Instant::now();
        latency.start(now);
        latency.acknowledge(now + Duration::from_secs(60));
        assert_eq!(latency.deadline(now), now + Duration::from_secs(15));
        for _ in 0..8 {
            latency.start(now);
            latency.acknowledge(now + Duration::from_millis(20));
        }
        assert_eq!(latency.deadline(now), now + Duration::from_secs(5));
    }
}
