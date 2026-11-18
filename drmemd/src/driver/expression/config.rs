use crate::logic::compile::{Expr, Program};
use drmem_api::{device, driver::DriverConfig, Error, Result};
use std::{collections::BTreeMap, sync::Arc};
use tracing::warn;

#[derive(serde::Deserialize)]
struct RawParams {
    #[serde(default)]
    vars: BTreeMap<String, device::Name>,
    expr: Arc<str>,
    units: Option<String>,
}

pub struct Params {
    // The variables used by the expression. The index of a variable
    // in this vector is the index used by the compiled expression.
    pub vars: Vec<(String, device::Name)>,
    pub expr: Expr,
    pub units: Option<String>,
}

impl TryFrom<DriverConfig> for Params {
    type Error = Error;

    fn try_from(cfg: DriverConfig) -> std::result::Result<Self, Self::Error> {
        parse(&cfg)
    }
}

// Convert the driver configuration into `Params`. The expression is
// compiled here so errors are reported when the driver is configured.

pub fn parse(cfg: &DriverConfig) -> Result<Params> {
    let RawParams { vars, expr, units } = cfg.parse_into()?;
    let vars: Vec<(String, device::Name)> = vars.into_iter().collect();
    let names: Vec<String> = vars.iter().map(|(k, _)| k.clone()).collect();
    let out = ["output".to_owned()];
    let Program(expr, _) =
        Program::compile(&format!("{expr} -> {{output}}"), &(&names, &out))
            .map(Program::optimize)?;

    if matches!(expr, Expr::Nothing) {
        warn!("expression never generates a value")
    }
    Ok(Params { vars, expr, units })
}

#[cfg(test)]
mod tests {
    use super::{parse, Params};
    use crate::logic::compile::Expr;
    use drmem_api::{device, driver::DriverConfig, Error, Result};

    fn make_cfg(text: &str) -> Result<Params> {
        parse(&Into::<DriverConfig>::into(
            toml::from_str::<toml::value::Table>(text)
                .map_err(|e| Error::ConfigError(format!("{}", e)))?,
        ))
    }

    #[test]
    fn test_cfg() {
        let cfg = make_cfg(
            "expr = \"{temp} * 1.8 + 32.0\"
units = \"°F\"
vars.temp = \"weather:temperature\"
",
        )
        .unwrap();

        assert_eq!(cfg.vars.len(), 1);
        assert_eq!(cfg.vars[0].0, "temp");
        assert_eq!(
            cfg.vars[0].1,
            device::Name::try_from("weather:temperature").unwrap()
        );
        assert_eq!(cfg.units.as_deref(), Some("°F"));
        assert!(matches!(cfg.expr, Expr::Add(..)));
    }

    #[test]
    fn test_cfg_no_vars() {
        let cfg = make_cfg("expr = \"{utc:hour} + 1\"").unwrap();

        assert!(cfg.vars.is_empty());
        assert_eq!(cfg.units, None);
    }

    #[test]
    fn test_cfg_var_order() {
        // Variables are sorted by name, regardless of how they're
        // defined or used, and the compiled expression refers to
        // them by their position.

        let cfg = make_cfg(
            "expr = \"{b} - {a}\"
vars.b = \"dev:b\"
vars.a = \"dev:a\"
",
        )
        .unwrap();

        assert_eq!(
            cfg.vars.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(),
            ["a", "b"]
        );
        assert_eq!(
            cfg.expr,
            Expr::Sub(Box::new(Expr::Var(1)), Box::new(Expr::Var(0)))
        );
    }

    #[test]
    fn test_cfg_time_solar() {
        let cfg = make_cfg("expr = \"{utc:minute}\"").unwrap();

        assert!(cfg.expr.uses_time().is_some());
        assert!(!cfg.expr.uses_solar());

        let cfg = make_cfg("expr = \"{solar:alt}\"").unwrap();

        assert!(cfg.expr.uses_time().is_none());
        assert!(cfg.expr.uses_solar());

        let cfg = make_cfg("expr = \"{a}\"\nvars.a = \"dev:a\"").unwrap();

        assert!(cfg.expr.uses_time().is_none());
        assert!(!cfg.expr.uses_solar());
    }

    #[test]
    fn test_cfg_errors() {
        // Missing expression.

        assert!(make_cfg("vars.a = \"dev:a\"").is_err());

        // Undefined variable.

        assert!(make_cfg("expr = \"{a} + 1\"").is_err());
        assert!(make_cfg("expr = \"{b} + 1\"\nvars.a = \"dev:a\"").is_err());

        // Bad syntax.

        assert!(make_cfg("expr = \"{a} +\"\nvars.a = \"dev:a\"").is_err());

        // The target of the expression is implicit.

        assert!(make_cfg("expr = \"{a} -> {a}\"\nvars.a = \"dev:a\"").is_err());

        // Bad device name.

        assert!(make_cfg("expr = \"{a}\"\nvars.a = \"bad name\"").is_err());
        assert!(make_cfg("expr = \"{a}\"\nvars.a = 5").is_err());
    }
}
