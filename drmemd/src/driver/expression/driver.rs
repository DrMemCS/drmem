use super::{config, device};
use crate::{
    driver::{mgr_body, MgrTask, Services},
    logic::compile,
};
use drmem_api::{
    device::Path,
    driver::{self, DriverConfig, Registrator, Reporter, RequestChan},
    Result,
};
use futures::future::pending;
use std::{convert::Infallible, sync::Arc};
use tokio::sync::{broadcast, Barrier};
use tokio_stream::StreamExt;
use tracing::{error, field, info_span, warn, Instrument};

pub struct Instance {
    expr: compile::Expr,
}

impl Instance {
    pub const NAME: &'static str = "expression";

    pub const SUMMARY: &'static str =
        "Computes a value from the values of other devices.";

    pub const DESCRIPTION: &'static str = include_str!("drv_expression.md");
}

impl<R: Reporter> driver::API<R> for Instance {
    type Config = config::Params;
    type HardwareType = device::Set<R>;

    async fn create_instance(cfg: &Self::Config) -> Result<Box<Self>> {
        // `Expr` isn't `Copy` but it is `Clone`.

        Ok(Box::new(Instance {
            expr: cfg.expr.clone(),
        }))
    }

    async fn run(&mut self, devices: &mut Self::HardwareType) -> Infallible {
        let device::Set {
            d_output,
            inputs,
            in_stream,
            time_ch,
            solar_ch,
        } = devices;
        let mut time = Arc::new((chrono::Utc::now(), chrono::Local::now()));
        let mut solar = None;

        loop {
            // Report the current value of the expression. This also
            // gives us an initial value when the driver starts.

            if let Some(v) =
                compile::eval(&self.expr, inputs, &time, solar.as_ref())
            {
                d_output.report_update(v).await
            }

            // Wait for the next event. If the expression doesn't use
            // time or solar data, the associated futures never
            // resolve.

            let wait_for_time = async {
                match time_ch.as_mut() {
                    None => pending().await,
                    Some(s) => StreamExt::next(s).await,
                }
            };
            let wait_for_solar = async {
                match solar_ch.as_mut() {
                    None => pending().await,
                    Some(ch) => ch.recv().await,
                }
            };

            #[rustfmt::skip]
            tokio::select! {
                biased;

                v = wait_for_solar => match v {
                    Ok(v) => solar = Some(v),
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        warn!("not handling solar info fast enough")
                    }
                    Err(broadcast::error::RecvError::Closed) => {
                        *solar_ch = None;
                        error!("solar info channel is closed -- this driver will no longer generate updates");
                    }
                },

                v = wait_for_time => match v {
                    Some(v) => time = v,
                    None => {
                        *time_ch = None;
                        error!("time channel is closed -- this driver will no longer generate updates");
                    }
                },

                Some((idx, reading)) = StreamExt::next(in_stream) => {
                    inputs[idx] = Some(reading.value)
                }
            }
        }
    }
}

// Launches an instance of the expression driver. It's similar to
// `manage_instance` in the parent module, except it also needs the
// `Services` to monitor devices and receive the time and solar data.

pub fn launch<R: Reporter>(
    cfg: DriverConfig,
    mut req_chan: RequestChan<R>,
    services: Services,
    max_history: Option<usize>,
    barrier: Arc<Barrier>,
) -> MgrTask {
    Box::pin(async move {
        let cfg = match config::Params::try_from(cfg) {
            Ok(cfg) => Ok(cfg),
            Err(e) => {
                error!("config error -- {}", &e);
                barrier.wait().await;
                Err(e)
            }
        }?;

        let devices: Result<device::Set<R>> = async {
            let mut set = device::Set::register_devices(
                &mut req_chan,
                Option::<&Path>::None,
                &cfg,
                max_history,
            )
            .await?;

            set.connect(services, &cfg).await?;
            Ok(set)
        }
        .instrument(info_span!("register", cfg = field::Empty))
        .await;

        // Sync with the main loop so it can move on to the next
        // driver.

        barrier.wait().await;

        Ok(mgr_body::<Instance, R>(devices?, cfg).await)
    })
}

#[cfg(test)]
mod tests {
    use super::{config, device, Instance};
    use crate::logic::{solar::SolarInfo, tod};
    use chrono::{Datelike, TimeZone, Utc};
    use drmem_api::{
        device::{Reading, Value},
        driver::{self, DriverConfig, Reporter, API},
        Error,
    };
    use std::{sync::Arc, time::SystemTime};
    use tokio::sync::{broadcast, mpsc};
    use tokio_stream::{
        wrappers::{BroadcastStream, ReceiverStream},
        StreamMap,
    };

    struct TestReporter(mpsc::UnboundedSender<Value>);

    impl Reporter for TestReporter {
        async fn report_value(&mut self, value: Value) {
            let _ = self.0.send(value);
        }
    }

    #[tokio::test]
    async fn test_run() {
        let cfg = config::Params::try_from(Into::<DriverConfig>::into(
            toml::from_str::<toml::value::Table>(
                "expr = \"{a} * 2\"\nvars.a = \"dev:a\"",
            )
            .map_err(|e| Error::ConfigError(format!("{}", e)))
            .unwrap(),
        ))
        .unwrap();
        let (tx_out, mut rx_out) = mpsc::unbounded_channel();
        let (tx_in, rx_in) = mpsc::channel(10);
        let mut in_stream = StreamMap::new();

        in_stream.insert(0, Box::pin(ReceiverStream::new(rx_in)) as _);

        let mut set = device::Set {
            d_output: driver::ReadOnlyDevice::new(TestReporter(tx_out)),
            inputs: vec![None],
            in_stream,
            time_ch: None,
            solar_ch: None,
        };
        let mut inst = <Instance as API<TestReporter>>::create_instance(&cfg)
            .await
            .unwrap();

        tokio::spawn(async move {
            <Instance as API<TestReporter>>::run(&mut inst, &mut set).await
        });

        for (inp, out) in [(3, 6), (10, 20)] {
            tx_in
                .send(Reading {
                    ts: SystemTime::now(),
                    value: Value::Int(inp),
                })
                .await
                .unwrap();
            assert_eq!(rx_out.recv().await, Some(Value::Int(out)));
        }
    }

    fn make_params(text: &str) -> config::Params {
        config::Params::try_from(Into::<DriverConfig>::into(
            toml::from_str::<toml::value::Table>(text).unwrap(),
        ))
        .unwrap()
    }

    fn reading(v: i32) -> Reading {
        Reading {
            ts: SystemTime::now(),
            value: Value::Int(v),
        }
    }

    async fn start(cfg: &config::Params, mut set: device::Set<TestReporter>) {
        let mut inst = <Instance as API<TestReporter>>::create_instance(cfg)
            .await
            .unwrap();

        tokio::spawn(async move {
            <Instance as API<TestReporter>>::run(&mut inst, &mut set).await
        });
    }

    #[tokio::test]
    async fn test_run_waits_for_all_inputs() {
        let cfg = make_params(
            "expr = \"{a} + {b}\"\nvars.a = \"dev:a\"\nvars.b = \"dev:b\"",
        );
        let (tx_out, mut rx_out) = mpsc::unbounded_channel();
        let (tx_a, rx_a) = mpsc::channel(10);
        let (tx_b, rx_b) = mpsc::channel(10);
        let mut in_stream = StreamMap::new();

        in_stream.insert(0, Box::pin(ReceiverStream::new(rx_a)) as _);
        in_stream.insert(1, Box::pin(ReceiverStream::new(rx_b)) as _);

        let set = device::Set {
            d_output: driver::ReadOnlyDevice::new(TestReporter(tx_out)),
            inputs: vec![None, None],
            in_stream,
            time_ch: None,
            solar_ch: None,
        };
        start(&cfg, set).await;

        // Nothing is reported until both inputs have a value, so the
        // first report must be the sum of both.

        tx_a.send(reading(3)).await.unwrap();
        tx_b.send(reading(4)).await.unwrap();
        assert_eq!(rx_out.recv().await, Some(Value::Int(7)));

        // Updating either input generates a new value.

        tx_a.send(reading(10)).await.unwrap();
        assert_eq!(rx_out.recv().await, Some(Value::Int(14)));
        tx_b.send(reading(1)).await.unwrap();
        assert_eq!(rx_out.recv().await, Some(Value::Int(11)));
    }

    #[tokio::test]
    async fn test_run_constant() {
        // An expression without inputs reports its value at startup.

        let cfg = make_params("expr = \"2 * 21\"");
        let (tx_out, mut rx_out) = mpsc::unbounded_channel();
        let set = device::Set {
            d_output: driver::ReadOnlyDevice::new(TestReporter(tx_out)),
            inputs: vec![],
            in_stream: StreamMap::new(),
            time_ch: None,
            solar_ch: None,
        };

        start(&cfg, set).await;

        assert_eq!(rx_out.recv().await, Some(Value::Int(42)));
    }

    #[tokio::test]
    async fn test_run_solar() {
        let cfg = make_params("expr = \"{solar:alt}\"");
        let (tx_out, mut rx_out) = mpsc::unbounded_channel();
        let (tx_solar, solar_ch) = broadcast::channel(10);
        let set = device::Set {
            d_output: driver::ReadOnlyDevice::new(TestReporter(tx_out)),
            inputs: vec![],
            in_stream: StreamMap::new(),
            time_ch: None,
            solar_ch: Some(solar_ch),
        };
        start(&cfg, set).await;

        // There's no value until solar data arrives.

        for elevation in [12.5, -3.0] {
            assert!(tx_solar
                .send(Arc::new(SolarInfo {
                    elevation,
                    azimuth: 0.0,
                    right_ascension: 0.0,
                    declination: 0.0,
                }))
                .is_ok());
            assert_eq!(rx_out.recv().await, Some(Value::Flt(elevation)));
        }
    }

    #[tokio::test]
    async fn test_run_time() {
        let cfg = make_params("expr = \"{utc:year}\"");
        let (tx_out, mut rx_out) = mpsc::unbounded_channel();
        let (tx_time, rx_time) = broadcast::channel(10);
        let set = device::Set {
            d_output: driver::ReadOnlyDevice::new(TestReporter(tx_out)),
            inputs: vec![],
            in_stream: StreamMap::new(),
            time_ch: Some(tod::time_filter(
                BroadcastStream::new(rx_time),
                cfg.expr.uses_time().unwrap(),
            )),
            solar_ch: None,
        };
        start(&cfg, set).await;

        // The initial value uses the current time.

        assert_eq!(
            rx_out.recv().await,
            Some(Value::Int(chrono::Utc::now().year()))
        );

        let t = Utc.with_ymd_and_hms(2000, 6, 1, 12, 0, 0).unwrap();

        tx_time
            .send(Arc::new((t, t.with_timezone(&chrono::Local))))
            .unwrap();
        assert_eq!(rx_out.recv().await, Some(Value::Int(2000)));
    }
}
