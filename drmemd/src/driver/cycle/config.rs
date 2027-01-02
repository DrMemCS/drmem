use drmem_api::{device, driver::DriverConfig, Error};

#[derive(serde::Deserialize)]
pub struct Params {
    pub millis: u64,
    #[serde(default = "cfg_eab_default")]
    pub enabled_at_boot: bool,
    pub disabled: device::Value,
    pub enabled: Vec<device::Value>,
}

impl TryFrom<DriverConfig> for Params {
    type Error = Error;

    fn try_from(cfg: DriverConfig) -> std::result::Result<Self, Self::Error> {
        let params: Self = cfg.parse_into()?;

        // Make sure the 'enabled' parameter has at least one value to cycle
        // through.

        if params.enabled.len() == 0 {
            return Err(Error::ConfigError(
                "'enabled' parameter cannot be empty".into(),
            ));
        }

        // Make sure the 'millis' parameter is at least 50.

        if params.millis < 50 {
            return Err(Error::ConfigError(
                "'millis' parameter must be at least 50".into(),
            ));
        }

        Ok(params)
    }
}

fn cfg_eab_default() -> bool {
    false
}
