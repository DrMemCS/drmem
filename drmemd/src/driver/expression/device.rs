use super::config;
use crate::{
    driver::Services,
    logic::{solar, tod},
};
use drmem_api::{
    device::{self, Path},
    driver::{self, Reporter, ResettableState},
    Result,
};
use futures::future::try_join_all;
use tokio::sync::broadcast;
use tokio_stream::{wrappers::BroadcastStream, StreamMap};

pub type InputStream = StreamMap<usize, device::DataStream<device::Reading>>;

pub struct Set<R: Reporter> {
    pub d_output: driver::ReadOnlyDevice<device::Value, R>,

    // The latest reading of each variable, in the same order as
    // `Params::vars`.
    pub inputs: Vec<Option<device::Value>>,
    pub in_stream: InputStream,
    pub time_ch: Option<tod::TimeFilter>,
    pub solar_ch: Option<broadcast::Receiver<solar::Info>>,
}

impl<R: Reporter> Set<R> {
    // Starts monitoring the input devices and keeps the time-of-day
    // and solar handles, if the expression needs them.

    pub async fn connect(
        &mut self,
        services: Services,
        cfg: &config::Params,
    ) -> Result<()> {
        let streams = try_join_all(cfg.vars.iter().map(|(_, d)| {
            services.client.monitor_device(d.clone(), None, None)
        }))
        .await?;
        let in_stream: InputStream = streams.into_iter().enumerate().collect();

        self.inputs = vec![None; in_stream.len()];
        self.in_stream = in_stream;
        self.time_ch = cfg
            .expr
            .uses_time()
            .map(|tf| tod::time_filter(BroadcastStream::new(services.tod), tf));
        self.solar_ch = cfg.expr.uses_solar().then_some(services.solar);
        Ok(())
    }
}

impl<R: Reporter> driver::Registrator<R> for Set<R> {
    type Config = config::Params;

    async fn register_devices(
        core: &mut driver::RequestChan<R>,
        subpath: Option<&Path>,
        cfg: &Self::Config,
        max_history: Option<usize>,
    ) -> Result<Self> {
        let d_output = core
            .add_ro_device("output", subpath, cfg.units.as_deref(), max_history)
            .await?;

        Ok(Set {
            d_output,
            inputs: vec![],
            in_stream: StreamMap::new(),
            time_ch: None,
            solar_ch: None,
        })
    }
}

impl<R: Reporter> ResettableState for Set<R> {}

#[cfg(test)]
mod tests {
    use super::{config, Set};
    use crate::driver::Services;
    use drmem_api::{
        client,
        device::{Name, Reading, Value},
        driver::{
            self, DriverConfig, Registrator, Reporter, Request, RequestChan,
        },
        Error,
    };
    use std::time::SystemTime;
    use tokio::sync::{broadcast, mpsc};
    use tokio_stream::StreamExt;

    struct TestReporter;

    impl Reporter for TestReporter {
        async fn report_value(&mut self, _: Value) {}
    }

    fn make_params(text: &str) -> config::Params {
        config::Params::try_from(Into::<DriverConfig>::into(
            toml::from_str::<toml::value::Table>(text).unwrap(),
        ))
        .unwrap()
    }

    fn make_set() -> Set<TestReporter> {
        Set {
            d_output: driver::ReadOnlyDevice::new(TestReporter),
            inputs: vec![],
            in_stream: tokio_stream::StreamMap::new(),
            time_ch: None,
            solar_ch: None,
        }
    }

    // Builds `Services` along with the receiving end of the client
    // channel. The broadcast senders are returned so the channels
    // stay open.

    fn make_services() -> (
        Services,
        mpsc::Receiver<client::Request>,
        broadcast::Sender<crate::logic::tod::Info>,
        broadcast::Sender<crate::logic::solar::Info>,
    ) {
        let (tx, rx) = mpsc::channel(10);
        let (tod_tx, tod) = broadcast::channel(10);
        let (solar_tx, solar) = broadcast::channel(10);

        (
            Services {
                client: client::RequestChan::new(tx),
                tod,
                solar,
            },
            rx,
            tod_tx,
            solar_tx,
        )
    }

    // Replies to monitor requests. The device `dev:a` yields 1,
    // `dev:b` yields 2, and any other device is an error.

    fn spawn_monitor_handler(mut rx: mpsc::Receiver<client::Request>) {
        tokio::spawn(async move {
            while let Some(req) = rx.recv().await {
                let client::Request::MonitorDevice(t) = req else {
                    panic!("unexpected request")
                };
                let value = match t.req.0.to_string().as_str() {
                    "dev:a" => 1,
                    "dev:b" => 2,
                    _ => {
                        t.err(Error::NotFound);
                        continue;
                    }
                };

                t.ok(Box::pin(tokio_stream::once(Reading {
                    ts: SystemTime::now(),
                    value: Value::Int(value),
                })) as _)
            }
        });
    }

    #[tokio::test]
    async fn test_register_devices() {
        let (tx, mut rx) = mpsc::channel(10);
        let mut chan = RequestChan::<TestReporter>::new(
            "expression".into(),
            &drmem_api::device::Path::create("test").unwrap(),
            &tx,
        );
        let cfg = make_params("expr = \"1\"\nunits = \"V\"");
        let handler = tokio::spawn(async move {
            let Some(Request::AddReadonlyDevice {
                driver_name,
                dev_name,
                dev_units,
                max_history,
                rpy_chan,
            }) = rx.recv().await
            else {
                panic!("expected a device registration")
            };

            assert_eq!(&*driver_name, "expression");
            assert_eq!(dev_name, Name::create("test:output").unwrap());
            assert_eq!(dev_units.as_deref(), Some("V"));
            assert_eq!(max_history, Some(5));
            let _ = rpy_chan.send(Ok(TestReporter));
        });
        let set = Set::register_devices(&mut chan, None, &cfg, Some(5))
            .await
            .unwrap();

        handler.await.unwrap();
        assert!(set.inputs.is_empty());
        assert!(set.in_stream.is_empty());
        assert!(set.time_ch.is_none());
        assert!(set.solar_ch.is_none());
    }

    #[tokio::test]
    async fn test_register_devices_error() {
        let (tx, rx) = mpsc::channel(10);
        let mut chan = RequestChan::<TestReporter>::new(
            "expression".into(),
            &drmem_api::device::Path::create("test").unwrap(),
            &tx,
        );
        let cfg = make_params("expr = \"1\"");

        // With the core gone, registration fails.

        drop(rx);
        assert!(Set::register_devices(&mut chan, None, &cfg, None)
            .await
            .is_err());
    }

    #[tokio::test]
    async fn test_connect_inputs() {
        let (services, rx, _tod, _solar) = make_services();
        let cfg = make_params(
            "expr = \"{b} - {a}\"\nvars.b = \"dev:b\"\nvars.a = \"dev:a\"",
        );
        let mut set = make_set();

        spawn_monitor_handler(rx);
        set.connect(services, &cfg).await.unwrap();

        assert_eq!(set.inputs, vec![None, None]);
        assert_eq!(set.in_stream.len(), 2);
        assert!(set.time_ch.is_none());
        assert!(set.solar_ch.is_none());

        // The stream keys must match the variable indices (which are
        // sorted by name.)

        let mut seen = vec![];

        while let Some((idx, reading)) = set.in_stream.next().await {
            seen.push((idx, reading.value))
        }
        seen.sort_by_key(|(idx, _)| *idx);
        assert_eq!(seen, vec![(0, Value::Int(1)), (1, Value::Int(2))]);
    }

    #[tokio::test]
    async fn test_connect_error() {
        let (services, rx, _tod, _solar) = make_services();
        let cfg = make_params("expr = \"{a}\"\nvars.a = \"dev:unknown\"");
        let mut set = make_set();

        spawn_monitor_handler(rx);
        assert!(set.connect(services, &cfg).await.is_err());
    }

    #[tokio::test]
    async fn test_connect_time_solar() {
        // Only the time channel is needed.

        let (services, rx, _tod, _solar) = make_services();
        let mut set = make_set();

        spawn_monitor_handler(rx);
        set.connect(services, &make_params("expr = \"{utc:hour}\""))
            .await
            .unwrap();
        assert!(set.time_ch.is_some());
        assert!(set.solar_ch.is_none());

        // Only the solar channel is needed.

        let (services, rx, _tod, _solar) = make_services();
        let mut set = make_set();

        spawn_monitor_handler(rx);
        set.connect(services, &make_params("expr = \"{solar:alt}\""))
            .await
            .unwrap();
        assert!(set.time_ch.is_none());
        assert!(set.solar_ch.is_some());
    }
}
