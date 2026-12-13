//! Optional local projection. No transcript, waveform, model or device identifier.
//! The CLI uses a single current-thread Tokio runtime. Never block it on a slow viewer.
use super::Result;
use serde_json::{json, Value};
use std::{
    cell::RefCell,
    collections::VecDeque,
    io::Write,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

thread_local! {static BUS: RefCell<Option<Bus>>=const {RefCell::new(None)};}
struct Bus {
    start: Instant,
    seq: u64,
    generation: u64,
    metered: bool,
    queue: Arc<Mutex<VecDeque<Value>>>,
    writer: thread::JoinHandle<std::io::Result<()>>,
}
pub fn start() {
    let queue = Arc::new(Mutex::new(VecDeque::<Value>::new()));
    let input = queue.clone();
    let writer = thread::spawn(move || {
        let mut out = std::io::stdout().lock();
        loop {
            let value = input.lock().unwrap().pop_front();
            let Some(value) = value else {
                thread::park();
                continue;
            };
            writeln!(out, "{value}")?;
            out.flush()?;
            if value["state"] == "ended" {
                break;
            }
        }
        Ok(())
    });
    BUS.with(|bus| *bus.borrow_mut() = Some(Bus { start: Instant::now(), seq: 0, generation: 0, metered: false, queue, writer }));
    state("starting");
}
pub fn enabled() -> bool {
    BUS.with(|b| b.borrow().is_some())
}
pub fn meter(on: bool) {
    BUS.with(|b| {
        if let Some(bus) = b.borrow_mut().as_mut() {
            bus.metered = on;
        }
    });
}
pub fn finish() -> Result<()> {
    if let Some(mut bus) = BUS.with(|b| b.take()) {
        bus.publish("ended", 0, 0);
        wait_writer(bus.writer, Duration::from_secs(1))?;
    }
    Ok(())
}

fn wait_writer(writer: thread::JoinHandle<std::io::Result<()>>, timeout: Duration) -> Result<()> {
    // A redirected stdout can be full even after all devices have closed.
    // Do not let a stalled viewer keep the CLI alive forever.
    let deadline = Instant::now() + timeout;
    while !writer.is_finished() {
        if Instant::now() >= deadline {
            return Err("voice event consumer stalled while draining --events".into());
        }
        thread::sleep(Duration::from_millis(5));
    }
    writer.join().map_err(|_| "voice event writer stopped")?.map_err(|e| format!("voice event output failed: {e}"))?;
    Ok(())
}

impl Bus {
    fn event(&mut self, state: &str, peak: u64, delay_ms: u64) -> Value {
        let seq = self.seq;
        self.seq += 1;
        let now = self.start.elapsed().as_micros() as u64;
        json!({"schema":"cpt.voice-presentation/1","seq":seq,"generation":self.generation,
            "pts_us":now+delay_ms*1000,"state":state,"mouth":(peak.saturating_sub(5)*4).min(1000),
            "clock":if self.metered {"cpal"} else {"worker"}})
    }
    fn publish(&mut self, state: &str, peak: u64, delay_ms: u64) {
        let event = self.event(state, peak, delay_ms);
        enqueue(&mut self.queue.lock().unwrap(), event);
        self.writer.thread().unpark();
    }
}
pub fn state(state: &str) {
    BUS.with(|b| {
        if let Some(bus) = b.borrow_mut().as_mut() {
            if state == "interrupted" {
                bus.generation += 1;
            }
            bus.publish(state, 0, 0);
        }
    });
}
pub fn pcm(bytes: &[u8]) {
    BUS.with(|b| {
        if let Some(bus) = b.borrow_mut().as_mut().filter(|b| !b.metered) {
            let peak = bytes.as_chunks::<2>().0.iter().map(|raw| i16::from_le_bytes(*raw).unsigned_abs()).max().unwrap_or(0);
            bus.publish("speaking", u64::from(peak) * 1000 / 32768, 0);
        }
    });
}
pub fn level(line: &str) -> Result<()> {
    let mut fields = line.split_ascii_whitespace();
    let mut number = || fields.next().and_then(|v| v.parse::<u64>().ok()).ok_or("invalid playback meter");
    let (generation, delay, peak) = (number()?, number()?, number()?);
    if fields.next().is_some() || delay > 5000 || peak > 1000 {
        return Err("invalid playback meter".into());
    }
    BUS.with(|b| {
        if let Some(bus) = b.borrow_mut().as_mut().filter(|b| b.metered && b.generation == generation) {
            bus.publish("speaking", peak, delay);
        }
    });
    Ok(())
}

fn enqueue(queue: &mut VecDeque<Value>, event: Value) {
    // A stalled viewer loses old levels first. Never replay a cancelled turn.
    if event["state"] == "interrupted" {
        queue.clear();
    }
    if queue.len() == 16 {
        let level = queue.iter().position(|e| e["state"] == "speaking");
        if level.is_none() && event["state"] == "speaking" {
            return;
        }
        queue.remove(level.unwrap_or(0));
    }
    queue.push_back(event);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stalled_viewer_cannot_block_shutdown() {
        let (release, blocked) = std::sync::mpsc::channel();
        let writer = thread::spawn(move || {
            let _ = blocked.recv_timeout(Duration::from_secs(2));
            Ok(())
        });
        let result = wait_writer(writer, Duration::from_millis(20));
        release.send(()).unwrap();
        assert!(result.unwrap_err().to_string().contains("stalled"));
    }

    #[test]
    fn a_slow_display_cannot_resurrect_cancelled_levels() {
        let mut queue = VecDeque::new();
        for n in 0..128 {
            enqueue(&mut queue, json!({"state":"speaking","seq":n}));
        }
        assert_eq!(queue.len(), 16);
        enqueue(&mut queue, json!({"state":"interrupted"}));
        for n in 0..128 {
            enqueue(&mut queue, json!({"state":"speaking","seq":n}));
        }
        assert_eq!(queue.len(), 16);
        assert_eq!(queue[0]["state"], "interrupted");
        assert_eq!(queue[15]["seq"], 127);
    }
}
