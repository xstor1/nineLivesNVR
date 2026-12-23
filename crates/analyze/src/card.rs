//! Asks the driver how busy the graphics card is.

use std::sync::Arc;
use std::time::Duration;

use machine::Card;
use nvml_wrapper::Nvml;
use nvml_wrapper::enum_wrappers::device::TemperatureSensor;

use crate::queue::lock;
use crate::state::State;

const EVERY: Duration = Duration::from_secs(2);

/// Writes it to the status for ever. In a thread of its own that nobody waits
/// for, because a driver in trouble may not answer.
pub fn watch(state: &Arc<State>) -> anyhow::Result<()> {
    let nvml = Nvml::builder()
        .lib_path("libnvidia-ml.so.1".as_ref())
        .init()?;
    loop {
        let card = read(&nvml);
        lock(&state.analyzer).usage = card;
        std::thread::sleep(EVERY);
    }
}

/// The container is given one card, the one that is used here.
fn read(nvml: &Nvml) -> Card {
    let Ok(device) = nvml.device_by_index(0) else {
        return Card::default();
    };
    let share = |percent: u32| f64::from(percent) / 100.0;
    let memory = device.memory_info().ok();
    Card {
        busy: device.utilization_rates().ok().map(|u| share(u.gpu)),
        decoder: device
            .decoder_utilization()
            .ok()
            .map(|u| share(u.utilization)),
        memory_used: memory.as_ref().map(|m| m.used),
        memory_total: memory.as_ref().map(|m| m.total),
        temperature: device
            .temperature(TemperatureSensor::Gpu)
            .ok()
            .map(f64::from),
        watts: device.power_usage().ok().map(|mw| f64::from(mw) / 1000.0),
    }
}
