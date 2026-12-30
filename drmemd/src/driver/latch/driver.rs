use drmem_api::{
    device::Value,
    driver::{self, Reporter},
    Result,
};
use std::convert::Infallible;

use super::{config, device};

// This enum represents the two states in which the latch can be.

#[derive(Debug, PartialEq)]
enum LatchState {
    Idle,
    Tripped,
}

pub struct Instance {
    state: LatchState,
    trigger: bool,
    reset: bool,
    active_value: Value,
    inactive_value: Value,
}

impl<'a> Instance {
    pub const NAME: &'static str = "latch";

    pub const SUMMARY: &'static str = "Latches between two values.";

    pub const DESCRIPTION: &'static str = include_str!("drv_latch.md");

    /// Creates a new `Instance` instance.
    pub fn new(active_value: Value, inactive_value: Value) -> Instance {
        Instance {
            state: LatchState::Idle,
            trigger: false,
            reset: false,
            active_value,
            inactive_value,
        }
    }

    // Updates the state based on new inputs. Returns an optional
    // value. If `None`, then nothing needs to be reported.

    fn update_state<'b: 'a>(
        &'b mut self,
        reset: bool,
        delta_trigger: bool,
    ) -> (Option<&'a Value>, Option<&'a Value>) {
        match self.state {
            LatchState::Idle if !delta_trigger => (None, None),
            LatchState::Idle if reset => {
                (Some(&self.active_value), Some(&self.inactive_value))
            }
            LatchState::Idle => {
                self.state = LatchState::Tripped;
                (Some(&self.active_value), None)
            }

            LatchState::Tripped if reset => {
                self.state = LatchState::Idle;
                (Some(&self.inactive_value), None)
            }

            LatchState::Tripped => (None, None),
        }
    }

    // Handles a new setting of the `trigger` device. Only a
    // `false` to `true` transition trips the latch. Returns the
    // values, if any, to report to the `output` device, in order.

    fn on_trigger(
        &mut self,
        trigger: bool,
    ) -> (Option<&Value>, Option<&Value>) {
        let reset = self.reset;
        let rising = !self.trigger && trigger;

        self.trigger = trigger;
        self.update_state(reset, rising)
    }

    // Handles a new setting of the `reset` device. Returns the
    // values, if any, to report to the `output` device, in order.

    fn on_reset(&mut self, reset: bool) -> (Option<&Value>, Option<&Value>) {
        self.reset = reset;
        self.update_state(reset, false)
    }
}

impl<R: Reporter> driver::API<R> for Instance {
    type Config = config::Params;
    type HardwareType = device::Set<R>;

    async fn create_instance(cfg: &Self::Config) -> Result<Box<Self>> {
        // Build and return the future.

        Ok(Box::new(Instance::new(
            cfg.enabled.clone(),
            cfg.disabled.clone(),
        )))
    }

    async fn run(&mut self, devices: &mut Self::HardwareType) -> Infallible {
        // Initialize the reported state of the latch.

        devices.d_trigger.report_update(false).await;
        devices.d_reset.report_update(false).await;
        devices
            .d_output
            .report_update(self.inactive_value.clone())
            .await;

        loop {
            let device::Set {
                d_trigger, d_reset, ..
            } = &mut *devices;

            #[rustfmt::skip]
            let result = tokio::select! {
                Some((b, reply)) = d_trigger.next_setting() => {
                    let result = self.on_trigger(b);

                    reply.ok(b);
                    devices.d_trigger.report_update(b).await;
                    result
                }

                Some((b, reply)) = d_reset.next_setting() => {
                    let result = self.on_reset(b);

                    reply.ok(b);
                    devices.d_reset.report_update(b).await;
                    result
                }
            };

            if let Some(v) = result.0 {
                devices.d_output.report_update(v.clone()).await;
                if let Some(v) = result.1 {
                    devices.d_output.report_update(v.clone()).await;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_state_changes() {
        let mut latch = Instance::new(Value::Bool(true), Value::Bool(false));

        assert_eq!(latch.state, LatchState::Idle);
        assert_eq!((None, None), latch.update_state(false, false));

        {
            let (a, b) = latch.update_state(false, true);

            assert_eq!(Some(&Value::Bool(true)), a);
            assert!(b.is_none());
        }
        assert_eq!(latch.state, LatchState::Tripped);

        {
            let (a, b) = latch.update_state(false, true);

            assert!(a.is_none());
            assert!(b.is_none());
        }
        assert_eq!(latch.state, LatchState::Tripped);

        {
            let (a, b) = latch.update_state(false, false);

            assert!(a.is_none());
            assert!(b.is_none());
        }
        assert_eq!(latch.state, LatchState::Tripped);

        {
            let (a, b) = latch.update_state(false, true);

            assert!(a.is_none());
            assert!(b.is_none());
        }
        assert_eq!(latch.state, LatchState::Tripped);

        {
            let (a, b) = latch.update_state(false, false);

            assert!(a.is_none());
            assert!(b.is_none());
        }
        assert_eq!(latch.state, LatchState::Tripped);

        {
            let (a, b) = latch.update_state(true, false);

            assert_eq!(Some(&Value::Bool(false)), a);
            assert!(b.is_none());
        }
        assert_eq!(latch.state, LatchState::Idle);

        {
            let (a, b) = latch.update_state(false, false);

            assert!(a.is_none());
            assert!(b.is_none());
        }
        assert_eq!(latch.state, LatchState::Idle);

        {
            let (a, b) = latch.update_state(true, true);

            assert_eq!(Some(&Value::Bool(true)), a);
            assert_eq!(Some(&Value::Bool(false)), b);
        }
        assert_eq!(latch.state, LatchState::Idle);
    }

    // The `on_*` helpers track the levels of the `trigger` and
    // `reset` devices. Setting `reset` to `true` has to release a
    // tripped latch immediately, not on the next event.

    #[test]
    fn test_inputs() {
        let on = Value::Bool(true);
        let off = Value::Bool(false);
        let mut latch = Instance::new(on.clone(), off.clone());

        // Only a rising edge of `trigger` trips the latch.

        assert_eq!((Some(&on), None), latch.on_trigger(true));
        assert_eq!(latch.state, LatchState::Tripped);
        assert_eq!((None, None), latch.on_trigger(true));
        assert_eq!((None, None), latch.on_trigger(false));
        assert_eq!(latch.state, LatchState::Tripped);

        // Setting `reset` releases the latch right away.

        assert_eq!((Some(&off), None), latch.on_reset(true));
        assert_eq!(latch.state, LatchState::Idle);

        // While `reset` is held, a rising edge of `trigger` pulses
        // the output instead of tripping the latch.

        assert_eq!((Some(&on), Some(&off)), latch.on_trigger(true));
        assert_eq!(latch.state, LatchState::Idle);

        // Once `reset` is released, the latch can trip again.

        assert_eq!((None, None), latch.on_reset(false));
        assert_eq!((None, None), latch.on_trigger(false));
        assert_eq!((Some(&on), None), latch.on_trigger(true));
        assert_eq!(latch.state, LatchState::Tripped);
    }
}
