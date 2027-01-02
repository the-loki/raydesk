//! Coming back at a certain moment.

use crate::desk::Desk;
use gpui::{Context, Task};
use std::time::Instant;

/// Comes back once, at the moment that was set last.
#[derive(Default)]
pub(crate) struct Alarm(Option<(Instant, Task<()>)>);

impl Alarm {
    /// Calls `ring` at this moment and never before it. Nothing is left to wait for without one.
    pub(crate) fn set(
        &mut self,
        at: Option<Instant>,
        cx: &mut Context<Desk>,
        ring: fn(&mut Desk, &mut Context<Desk>),
    ) {
        if self.0.as_ref().map(|(set, _)| *set) == at {
            return;
        }
        self.0 = at.map(|at| {
            let task = cx.spawn(async move |this, cx| {
                while let Some(left) = at.checked_duration_since(Instant::now())
                    && !left.is_zero()
                {
                    cx.background_executor().timer(left).await;
                }
                let _ = this.update(cx, ring);
            });
            (at, task)
        });
    }
}
