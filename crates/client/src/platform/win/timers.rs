use windows::Win32::{
    Media::{timeBeginPeriod, timeEndPeriod},
    System::Threading::*,
};

/// Waits end within about a millisecond while this lives. Windows otherwise looks at its timers
/// only 64 times a second, so a wait of one millisecond takes up to sixteen.
pub(crate) struct PreciseTimers;

impl PreciseTimers {
    pub fn start() -> Self {
        let state = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED
                | PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
            StateMask: 0,
        };
        unsafe {
            // Windows 11 slows down programs without a visible window. Older versions, which
            // do not, refuse this.
            let _ = SetProcessInformation(
                GetCurrentProcess(),
                ProcessPowerThrottling,
                (&raw const state).cast(),
                size_of_val(&state) as u32,
            );
            timeBeginPeriod(1);
        }
        Self
    }
}

impl Drop for PreciseTimers {
    fn drop(&mut self) {
        unsafe { timeEndPeriod(1) };
    }
}

#[tokio::test]
async fn short_waits_end_in_time() {
    use std::time::{Duration, Instant};
    const MOMENT: Duration = Duration::from_millis(1);

    let _timers = PreciseTimers::start();
    let (_open, events) = std::sync::mpsc::channel::<()>();
    let start = Instant::now();
    for _ in 0..20 {
        let _ = events.recv_timeout(MOMENT);
    }
    let blocking = start.elapsed();
    for _ in 0..20 {
        tokio::time::sleep(MOMENT).await;
    }
    let sleeping = start.elapsed() - blocking;
    println!("20 waits of 1 ms: {blocking:?} blocking, {sleeping:?} in tasks");
    assert!(blocking.max(sleeping) < Duration::from_millis(120));
}
