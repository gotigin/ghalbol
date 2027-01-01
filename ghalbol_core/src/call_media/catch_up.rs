//! Gets the voice back to now after a network pause.
//!
//! What was held back arrives all at once. [`neteq`] plays it from the start, and shortens the delay by
//! a tenth of the time that passes at most, and only from two seconds after the pause. After a second
//! without network that takes ten more, in which two people talk over each other. Here the voice is
//! played faster for as long as much more waits than the network needs. No word is left out.

use neteq::api::neteq_controller::{
    NetEqController, NetEqControllerConfig, NetEqStatus, PacketArrivedInfo,
};
use neteq::neteq::decision_logic::DecisionLogic;
use neteq::neteq::delay_manager::DelayManager;
use neteq::{Config, Mode, Operation};

use super::SAMPLE_RATE_HZ;

pub(super) struct CatchUp {
    usual: DecisionLogic,
}

/// So much more than the target may wait and is left to the usual, slower way.
const SPARE_MS: usize = 100;

impl CatchUp {
    pub(super) fn new(config: &Config, controller: NetEqControllerConfig) -> Self {
        let delay = DelayManager::new(&config.delay_manager, controller.tick_timer.clone());
        Self { usual: DecisionLogic::new(controller, Box::new(delay)) }
    }

    fn is_late(&self, status: &NetEqStatus) -> bool {
        let waiting = status.packet_buffer_info.span_samples * 1_000 / SAMPLE_RATE_HZ as usize;
        waiting > self.usual.target_level_ms().max(0) as usize + SPARE_MS
            // Nothing is missing at this place.
            && status.next_packet.is_some_and(|next| next.timestamp == status.target_timestamp)
            && !matches!(status.last_mode, Mode::Expand | Mode::CodecPlc)
    }
}

impl NetEqController for CatchUp {
    fn get_decision(&mut self, status: &NetEqStatus, reset_decoder: &mut bool) -> Operation {
        match self.usual.get_decision(status, reset_decoder) {
            Operation::Normal if self.is_late(status) => Operation::Accelerate,
            usual => usual,
        }
    }

    // Everything else is left as it is.

    fn reset(&mut self) {
        self.usual.reset();
    }
    fn soft_reset(&mut self) {
        self.usual.soft_reset();
    }
    fn register_empty_packet(&mut self) {
        self.usual.register_empty_packet();
    }
    fn set_sample_rate(&mut self, fs_hz: i32, output_size_samples: usize) {
        self.usual.set_sample_rate(fs_hz, output_size_samples);
    }
    fn set_maximum_delay(&mut self, delay_ms: i32) -> bool {
        self.usual.set_maximum_delay(delay_ms)
    }
    fn set_minimum_delay(&mut self, delay_ms: i32) -> bool {
        self.usual.set_minimum_delay(delay_ms)
    }
    fn set_base_minimum_delay(&mut self, delay_ms: i32) -> bool {
        self.usual.set_base_minimum_delay(delay_ms)
    }
    fn get_base_minimum_delay(&self) -> i32 {
        self.usual.get_base_minimum_delay()
    }
    fn expand_decision(&mut self, operation: Operation) {
        self.usual.expand_decision(operation);
    }
    fn add_sample_memory(&mut self, value: i32) {
        self.usual.add_sample_memory(value);
    }
    fn target_level_ms(&self) -> i32 {
        self.usual.target_level_ms()
    }
    fn unlimited_target_level_ms(&self) -> i32 {
        self.usual.unlimited_target_level_ms()
    }
    fn packet_arrived(
        &mut self,
        fs_hz: i32,
        should_update_stats: bool,
        info: &PacketArrivedInfo,
    ) -> Option<i32> {
        self.usual.packet_arrived(fs_hz, should_update_stats, info)
    }
    fn notify_muted_state(&mut self) {
        self.usual.notify_muted_state();
    }
    fn peak_found(&self) -> bool {
        self.usual.peak_found()
    }
    fn get_filtered_buffer_level(&self) -> i32 {
        self.usual.get_filtered_buffer_level()
    }
    fn set_sample_memory(&mut self, value: i32) {
        self.usual.set_sample_memory(value);
    }
    fn noise_fast_forward(&self) -> usize {
        self.usual.noise_fast_forward()
    }
    fn packet_length_samples(&self) -> usize {
        self.usual.packet_length_samples()
    }
    fn set_packet_length_samples(&mut self, value: usize) {
        self.usual.set_packet_length_samples(value);
    }
    fn set_prev_time_scale(&mut self, value: bool) {
        self.usual.set_prev_time_scale(value);
    }
}
