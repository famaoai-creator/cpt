use super::Result;
use serde::Deserialize;
use std::collections::VecDeque;

const MAX_PENDING_FRAMES: usize = 25;

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Verdict {
    Resume,
    Cancel,
}

#[derive(Default)]
pub(super) struct Turns {
    last_id: u64,
    response: Option<Response>,
    pub(super) interruptions: u64,
    pub(super) resumptions: u64,
    pub(super) dropped_frames: u64,
}

struct Response {
    id: u64,
    pending: Option<VecDeque<Vec<u8>>>,
}

impl Turns {
    pub(super) fn begin(&mut self, id: u64) -> Result<()> {
        if self.response.is_some() || id <= self.last_id {
            return Err("response IDs must increase and responses must not overlap".into());
        }
        self.last_id = id;
        self.response = Some(Response { id, pending: None });
        Ok(())
    }

    fn active(&mut self, id: u64) -> Result<&mut Response> {
        self.response
            .as_mut()
            .filter(|active| active.id == id)
            .ok_or_else(|| "control event has no matching active response".into())
    }

    pub(super) fn pause(&mut self, id: u64) -> Result<()> {
        let active = self.active(id)?;
        if active.pending.is_some() {
            return Err("response is already paused".into());
        }
        active.pending = Some(VecDeque::new());
        Ok(())
    }

    pub(super) fn decide(&mut self, id: u64, verdict: Verdict) -> Result<VecDeque<Vec<u8>>> {
        let queued = self
            .active(id)?
            .pending
            .take()
            .ok_or("response is not paused")?;
        match verdict {
            Verdict::Resume => {
                self.resumptions += 1;
                Ok(queued)
            }
            Verdict::Cancel => {
                self.dropped_frames += queued.len() as u64;
                self.interruptions += 1;
                self.response = None;
                Ok(VecDeque::new())
            }
        }
    }

    pub(super) fn finish(&mut self, id: u64) -> Result<()> {
        if self.active(id)?.pending.is_some() {
            return Err("response ended before interruption was resolved".into());
        }
        self.response = None;
        Ok(())
    }

    pub(super) fn drain(&self) -> Result<()> {
        if self.response.is_some() {
            return Err("active response was not closed".into());
        }
        Ok(())
    }

    pub(super) fn forward(&mut self, id: u64, pcm: &[u8]) -> Result<bool> {
        if id == 0 || id > self.last_id {
            return Err("audio has an unknown response ID".into());
        }
        let active = self.response.as_mut().filter(|active| active.id == id);
        match active {
            Some(Response { pending: None, .. }) => Ok(true),
            Some(Response {
                pending: Some(queue),
                ..
            }) => {
                if queue.len() >= MAX_PENDING_FRAMES {
                    return Err("paused response exceeded 500 ms of pending audio".into());
                }
                queue.push_back(pcm.to_vec());
                Ok(false)
            }
            None => {
                self.dropped_frames += 1;
                Ok(false)
            }
        }
    }

    pub(super) fn accepts_caption(&self, id: u64) -> Result<bool> {
        if id == 0 || id > self.last_id {
            return Err("caption has an unknown response ID".into());
        }
        Ok(self.response.as_ref().is_some_and(|active| active.id == id))
    }
}
