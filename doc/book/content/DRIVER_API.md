# Driver API

This page is a reference for the types and methods a driver author uses.
Everything here comes from the `drmem-api` crate. For a walk-through of
writing a driver, see [Writing Device Drivers](DRIVER_TUTORIAL.md).

- [Overview](#overview)
- [Traits a driver implements](#traits-a-driver-implements)
- [Configuration](#configuration)
- [Registering devices](#registering-devices)
- [Device handles](#device-handles)
- [Standard device classes](#standard-device-classes)
- [Values and types](#values-and-types)
- [Device names](#device-names)
- [Errors](#errors)
- [Cancel safety](#cancel-safety)

## Overview

A driver is made of three pieces. Each maps to a type that you write:

| You write                      | It implements              | Purpose |
|--------------------------------|----------------------------|---------|
| A configuration type (`Config`) | `TryFrom<DriverConfig>`    | Validates the `cfg` table from `drmem.toml`. |
| A device set (`HardwareType`)   | `Registrator` + `ResettableState` | Registers devices and holds their handles. |
| An instance (`Instance`)        | `API`                      | Creates the driver's resources and runs its main loop. |

The most-used items are exported from these places:

| Path                    | Items |
|-------------------------|-------|
| `drmem_api`             | `Error`, `Result<T>` |
| `drmem_api::device`     | `Value`, `ColorType`, `ReadCompat`, `ReadWriteCompat`, `Reading`, `DataStream`, `Name`, `Path`, `Base` |
| `drmem_api::driver`     | `API`, `Registrator`, `ResettableState`, `Reporter`, `DriverConfig`, `RequestChan`, `ReadOnlyDevice`, `ReadWriteDevice`, `OverridableDevice`, `SettingResponder`, `RxDeviceSetting`, `TxDeviceSetting`, `SettingRequest`, `Name` |
| `drmem_api::driver::classes` | `Switch`, `Dimmer`, `ColorBulb`, `Weather`, `WeatherConfig`, `WeatherUnits`, `SwitchProperty` |

Don't confuse `driver::Name` (an `Arc<str>` holding a driver's name) with
`device::Name` (a full device name.)

Here is a skeleton showing how the pieces fit together:

```rust
use drmem_api::{
    device::Path,
    driver::{
        DriverConfig, ReadOnlyDevice, ReadWriteDevice, Registrator, Reporter,
        RequestChan, ResettableState, API,
    },
    Error, Result,
};
use std::convert::Infallible;

// 1. Configuration.

pub struct Params {
    pub host: String,
}

impl TryFrom<DriverConfig> for Params {
    type Error = Error;

    fn try_from(cfg: DriverConfig) -> Result<Self> {
        Ok(Params {
            host: cfg.get_str("host")?,
        })
    }
}

// 2. The device set.

pub struct Set<R: Reporter> {
    error: ReadOnlyDevice<bool, R>,
    enable: ReadWriteDevice<bool, R>,
}

impl<R: Reporter> ResettableState for Set<R> {}

impl<R: Reporter> Registrator<R> for Set<R> {
    type Config = Params;

    async fn register_devices(
        drc: &mut RequestChan<R>,
        subpath: Option<&Path>,
        _cfg: &Params,
        max_history: Option<usize>,
    ) -> Result<Self> {
        Ok(Set {
            error: drc
                .add_ro_device("error", subpath, None, max_history)
                .await?,
            enable: drc
                .add_rw_device("enable", subpath, None, max_history)
                .await?,
        })
    }
}

// 3. The instance.

pub struct Instance {
    host: String,
}

impl Instance {
    pub const NAME: &'static str = "example";
    pub const SUMMARY: &'static str = "An example driver.";
    pub const DESCRIPTION: &'static str = "A longer description.";
}

impl<R: Reporter> API<R> for Instance {
    type Config = Params;
    type HardwareType = Set<R>;

    async fn create_instance(cfg: &Params) -> Result<Box<Self>> {
        Ok(Box::new(Instance {
            host: cfg.host.clone(),
        }))
    }

    async fn run(&mut self, devices: &mut Set<R>) -> Infallible {
        loop {
            devices.error.report_update(false).await;

            match devices.enable.next_setting().await {
                Some((value, reply)) => {
                    // Apply `value` to `self.host`, then acknowledge it.
                    devices.enable.report_update(value).await;
                    reply.ok(value)
                }
                None => panic!("core closed the setting channel"),
            }
        }
    }
}
```

## Traits a driver implements

### `API<R: Reporter>`

The entry point of a driver. `R` is the backend's `Reporter` type; a driver
is generic over it (`impl<R: Reporter> API<R> for Instance`) and never names
a concrete type. `API` requires `Send + Sync`.

| Item | Description |
|------|-------------|
| `type Config: TryFrom<DriverConfig> + Send + Sync` | The parsed configuration. Use `()` for a driver with no parameters. The conversion's error type must implement `Display` and convert into `drmem_api::Error` (`Error` itself or `Infallible`.) |
| `type HardwareType: Registrator<R, Config = Self::Config>` | The device set. Its `Config` must be the same type as the driver's. |
| `fn create_instance(cfg: &Self::Config) -> impl Future<Output = Result<Box<Self>>> + Send` | Builds the instance and opens its resources (sockets, handles, ...). Called at start-up and on every restart. |
| `fn run<'a>(&'a mut self, devices: &'a mut Self::HardwareType) -> impl Future<Output = Infallible> + Send` | The driver's main loop. It never returns. |

Behavior of the driver manager:

- If `TryFrom<DriverConfig>` or `register_devices()` fails, the instance
  isn't started and the error is logged.
- If `create_instance()` returns `Err`, or `run()` panics, the error is
  logged, the manager waits, calls `reset_state()` on the device set, and
  tries again. The wait starts at 5 seconds and doubles on each failure, up
  to 10 minutes. A successful `create_instance()` resets it to 5 seconds.
- `run()` should only exit by panicking, and only for unrecoverable errors.
  Handle expected hardware problems inside the loop.

`drmemd` also expects `Instance` to define three associated constants. They
aren't part of the trait, but a driver can't be added to the driver table
without them:

| Constant | Type | Description |
|----------|------|-------------|
| `NAME` | `&'static str` | The name used in `drmem.toml` (`driver = "..."`.) |
| `SUMMARY` | `&'static str` | One-line description. |
| `DESCRIPTION` | `&'static str` | Long description, usually `include_str!("...md")`. |

### `Registrator<R: Reporter>`

Implemented by the device set. It is `Sized + Send` and requires
`ResettableState`.

| Item | Description |
|------|-------------|
| `type Config: Send + Sync` | The configuration passed to `register_devices()`. |
| `fn register_devices<'a>(drc: &'a mut RequestChan<R>, subpath: Option<&'a Path>, cfg: &'a Self::Config, max_history: Option<usize>) -> impl Future<Output = Result<Self>> + Send` | Registers every device and returns the set of handles. |

Parameters of `register_devices()`:

| Parameter | Description |
|-----------|-------------|
| `drc` | The channel to the core. Use it to register devices. |
| `subpath` | An optional path placed between the instance's prefix and each device's base name. `drmemd` passes `None`. A driver that manages several pieces of hardware (the `hue` driver, for instance) passes a different sub-path for each. |
| `cfg` | The instance's configuration. Only use it to change device *names or units*. Don't open resources here; do that in `create_instance()`. |
| `max_history` | The user's history limit for the driver's devices. Pass it unchanged to every `add_*_device()` call. The simple backend only ever saves one point, and ignores it. Redis treats it as a hint: it may keep more than the limit but won't let history grow without bound. `None` means unlimited. |

The device set can be a struct, a tuple struct, an enum, or a collection of
handles. A driver can also reuse a [standard class](#standard-device-classes)
as its `HardwareType`.

### `ResettableState`

```rust
pub trait ResettableState {
    fn reset_state(&mut self) {}
}
```

The manager calls `reset_state()` on the device set before it restarts a
failed instance. The default does nothing, so a set made only of read-only
and `ReadWriteDevice` handles needs just an empty `impl`. If the set holds
[`OverridableDevice`](#overridabledevicet-r) handles, override the method to
reset each one.

The standard classes aren't all equal here. `ColorBulb` forwards the reset to
its overridable devices, but `Switch` and `Dimmer` don't, so a driver that
wraps them should call `reset_state()` on the overridable devices itself, as
the `tplink` driver's `Set` does.

### `Reporter`

```rust
pub trait Reporter: Send + Sync + 'static {
    fn report_value(&mut self, value: device::Value) -> impl Future<Output = ()> + Send;
}
```

The backend supplies the `Reporter` for each device; it's how a reading
gets stored. A driver never implements it, except in unit tests (where you
can use a type that forwards values to a channel.) A driver just carries `R`
as a generic parameter of its device handles. The `report_update()` method of
a handle calls `report_value()` for you.

## Configuration

### `DriverConfig`

Wraps the `cfg` table of the driver's entry in `drmem.toml`. It's
`Clone + Debug + Default` and dereferences to a `toml::Table`, so all the
table's methods are available too.

| Method | Description |
|--------|-------------|
| `get(&self, key: &str) -> Option<&toml::Value>` | Returns the raw value for `key`, if present. |
| `get_str(&self, key: &str) -> Result<String>` | Returns a string parameter. `Error::ConfigError` if the key is missing or isn't a string. |
| `parse_into<T: DeserializeOwned>(&self) -> Result<T>` | Deserializes the whole table into a `serde` type. `Error::ConfigError("config parse error: ...")` on failure. |

`DriverConfig` also implements `From<toml::Table>`, and
`From<DriverConfig> for toml::Table`.

The usual way to write a driver's configuration is a `Deserialize` struct
and a one-line conversion:

```rust
#[derive(serde::Deserialize)]
pub struct Params {
    pub millis: u64,
    pub enabled: device::Value,
}

impl TryFrom<driver::DriverConfig> for Params {
    type Error = Error;

    fn try_from(cfg: driver::DriverConfig) -> Result<Self> {
        cfg.parse_into()
    }
}
```

A driver with no parameters can set `type Config = ();`. `DriverConfig`
converts to `()` without error. `Value`, `Path`, and the other `drmem-api`
types in the config struct implement `Deserialize`, so they can appear in
it directly. Because they validate their input, a bad value is reported as a
`ConfigError` when the configuration is parsed.

## Registering devices

### `RequestChan<R: Reporter>`

The handle a driver uses to talk to the core. DrMem creates it and passes
it to `register_devices()`. All devices registered through one `RequestChan`
share the instance's *prefix*, which comes from the `prefix` field in
`drmem.toml`. The full name of a device is `prefix[:subpath]:base-name`.

All three methods are `async`, take `&self`, and return `Result<handle>`. The
type `T` is the Rust type of the device's value (see
[Values and types](#values-and-types)); it is usually inferred from the field
type that receives the result.

| Method | Returns | `T` must be |
|--------|---------|-------------|
| `add_ro_device<T, B>(name, subpath, units, max_history)` | `ReadOnlyDevice<T, R>` | `ReadCompat` |
| `add_rw_device<T, B>(name, subpath, units, max_history)` | `ReadWriteDevice<T, R>` | `ReadWriteCompat` |
| `add_overridable_device<T, B>(name, subpath, units, override_duration, max_history)` | `OverridableDevice<T, R>` | `ReadWriteCompat + Debug` |

| Parameter | Type | Description |
|-----------|------|-------------|
| `name` | `B: TryInto<Base> + Display` | The base name. Pass a `&str`, `String`, or `&String`. |
| `subpath` | `Option<&Path>` | Placed between the prefix and the base name. Usually the `subpath` argument from `register_devices()`. |
| `units` | `Option<&str>` | Engineering units shown to clients (`"%"`, `"°F"`, ...). `None` for unit-less devices such as booleans. |
| `override_duration` | `Option<Duration>` | How long an override lasts before DrMem reasserts its setting. `None` means an override lasts until the hardware again matches the setting. |
| `max_history` | `Option<usize>` | The history hint. Pass through the value from `register_devices()`. |

Errors:

| Error | Meaning |
|-------|---------|
| `ConfigError("bad base name")` | `name` isn't a valid [base name](#device-names). |
| `DeviceDefined(name)` | The core refused the registration -- another driver already registered that name. |
| `MissingPeer("can't communicate with core")` | The core has shut down. The driver may as well exit. |

For read-write and overridable devices, the backend also returns the last
value that was saved for the device. The handle is initialized with it (see
`get_last()`). If the saved value can't be converted to `T` -- say the type
changed between releases -- it is silently dropped.

Registering a device doesn't report a value. The driver is responsible for
reporting its first reading.

## Device handles

A handle is what `add_*_device()` returns. It couples the typed value of the
device with the channel (a `Reporter`) used to store readings and, for
settable devices, the channel on which settings arrive. The type parameter
`T` makes the compiler check every value a driver reports or receives; see
[Device Handles](DRIVER_TUTORIAL.md#device-handles) in the tutorial.

| Handle | Settable? | Use it for |
|--------|-----------|------------|
| [`ReadOnlyDevice<T, R>`](#readonlydevicet-r) | No | Sensors and status. |
| [`ReadWriteDevice<T, R>`](#readwritedevicet-r) | Yes | Hardware that only DrMem controls. |
| [`OverridableDevice<T, R>`](#overridabledevicet-r) | Yes | Hardware that others can also control (wall switches, phone apps.) |

### `ReadOnlyDevice<T, R>`

`T: ReadCompat`.

| Method | Description |
|--------|-------------|
| `new(reporter: R) -> Self` | Creates a handle. Drivers get handles from `RequestChan`; this is mostly for tests. |
| `report_update(&mut self, value: T) -> impl Future<Output = ()>` | Stores a new reading, timestamped when it's reported. The handle doesn't filter out unchanged values, so it's up to the driver to decide when a reading is worth storing. |

### `ReadWriteDevice<T, R>`

`T: ReadWriteCompat`. The driver decides what to do with each setting and
must answer every one.

| Method | Description |
|--------|-------------|
| `new(reporter: R, setting_chan: RxDeviceSetting, prev_val: Option<T>) -> Self` | Creates a handle. Mostly for tests. |
| `report_update(&mut self, value: T) -> impl Future<Output = ()>` | Stores a new reading and remembers it as the device's last value. After applying a setting, report the new value here. |
| `get_last(&self) -> Option<&T>` | The last value passed to `report_update()` or, before the first report, the value the backend had saved for the device. `None` if there isn't one. |
| `next_setting(&mut self) -> impl Future<Output = Option<SettingTransaction<T>>>` | Waits for the next setting. Returns `None` when the core has closed the channel (the driver should exit.) |

`next_setting()` yields a `(T, SettingResponder<T>)` pair. The value has
already been converted to `T`. A setting of the wrong type never gets this
far: the handle replies `Error::TypeError` to the client itself and drops the
request.

The driver must consume the `SettingResponder` by calling `ok()` or `err()`
(see [below](#settingrespondert)). A setting that's neither accepted nor
rejected leaves the client waiting.

Whether a setting is stored as a new reading is up to the driver. Calling
`report_update()` is what makes the new value visible to clients.

### `OverridableDevice<T, R>`

`T: ReadWriteCompat + Debug`. For hardware that DrMem and other agents
control. The device keeps track of the setting DrMem wants and the value the
hardware actually has, and decides when a difference means "someone overrode
DrMem" and when it means "DrMem's setting hasn't been applied yet."

A driver using this device follows three rules in its main loop:

1. Poll the hardware periodically and call `report_update()` with every
   reading, even when nothing seems to have changed.
2. Call `next_setting()` to receive settings (or reassertions) to apply.
3. After changing the hardware, poll it right away and call
   `report_update()` with the result. That first reading decides whether the
   setting took effect.

| Method | Description |
|--------|-------------|
| `new(reporter: R, setting_chan: RxDeviceSetting, desired_value: Option<T>, override_duration: Option<Duration>) -> Self` | Creates a handle. Mostly for tests. A `desired_value` (a value saved by the backend) is reported and returned by the first `next_setting()`, with no responder, so the hardware is restored to it. |
| `report_update(&mut self, value: T)` (async) | Reports what the hardware currently has. See the behavior below. **Not cancel-safe.** |
| `get_last(&self) -> Option<&T>` | The current value of the device. While overridden, it's the overriding value. `None` if nothing is known yet. |
| `next_setting(&mut self) -> Option<(T, Option<SettingResponder<T>>)>` (async) | Waits for a value that should be applied to the hardware. `None` means the core closed the channel. Cancel-safe. |

The `Option<SettingResponder<T>>` from `next_setting()` is `None` when no
client is waiting for an answer. That's the case when DrMem is reasserting
a setting: a value saved from an earlier run, a value being restored after an
override, or one reapplied because the hardware didn't take it. When it's
`Some`, reply to it.

How the device behaves, from the driver's point of view:

- **First reading.** With no saved value and no setting, the first
  `report_update()` is stored and becomes the device's baseline.
- **A setting arrives.** `next_setting()` records the setting as a new
  reading and hands it to the driver. A setting equal to the current value is
  acknowledged and a reading stored, but it isn't passed to the driver.
- **Hardware matches.** When `report_update()` reports the value DrMem
  asked for, the setting is complete and the device is back in sync. No
  additional reading is stored.
- **Hardware doesn't match.** If the reading after a setting isn't the
  requested value, the device logs a warning and `next_setting()` returns
  the setting again with no responder so the driver retries.
- **Override.** If the hardware changes by itself, the new reading is stored
  and the device becomes *overridden*. Settings that arrive during an
  override are acknowledged to the client and remembered, but they're **not**
  passed to the driver, so the hardware isn't changed.
- **End of override.** The override ends when a reading matches the
  remembered setting, or -- if `override_duration` is `Some` -- when the
  duration has passed since the latest differing reading. If the remembered
  setting differs from the hardware, `next_setting()` returns it (with no
  responder) so the driver restores it.
- **`reset_state()`.** Forgets everything, including the saved value. The
  next reading is stored and becomes the new baseline. The driver manager
  calls this when it restarts a driver; the device set must forward it.

`reset_state()` is a method of the `ResettableState` trait, so import the
trait to call it directly.

### `SettingResponder<T>`

`SettingResponder<T: ReadWriteCompat>` is how a driver answers a setting. It
is consumed by either method, so a setting can only be answered once.

| Method | Description |
|--------|-------------|
| `ok(self, value: T)` | Accept the setting. `value` is what's returned to the client, so reply with the value the hardware actually took -- a dimmer that clamps to 100.0 should return the clamped value. |
| `err(self, err: Error)` | Reject the setting. Use `Error::InvArgument` for a value the hardware can't use, or another variant for a hardware failure. The client receives it and the driver keeps running. |
| `new(tx: oneshot::Sender<Result<Value>>) -> Self` | Wraps a reply channel. For tests. |

### Setting channel types

These are plumbing. Drivers rarely name them, but they appear in signatures
and are needed to write tests.

| Type | Definition | Description |
|------|------------|-------------|
| `SettingRequest` | `(Value, oneshot::Sender<Result<Value>>)` | A raw setting (an untyped `Value` and a reply channel.) |
| `TxDeviceSetting` | `mpsc::Sender<SettingRequest>` | Held by the core; clients send settings through it. |
| `RxDeviceSetting` | `mpsc::Receiver<SettingRequest>` | Held by the handle; the source of `next_setting()`. |
| `SettingTransaction<T>` | `(T, SettingResponder<T>)` | What `ReadWriteDevice::next_setting()` yields. (`OverridableDevice` yields `(T, Option<SettingResponder<T>>)`.) |

## Standard device classes

The `driver::classes` module defines device sets for common hardware. Each is
a `Registrator` and a `ResettableState`, so a driver can use it as its
`HardwareType`, or embed it in its own device set. Drivers for the same class
of hardware should use these so their devices look identical to clients. See
[Device Classes](DRIVER_TUTORIAL.md#device-classes).

| Class | Config | Devices | Notes |
|-------|--------|---------|-------|
| `Switch<R>` | `Option<Duration>` | `error: ReadOnlyDevice<bool>`, `state: OverridableDevice<bool>`, `indicator: OverridableDevice<bool>` | |
| `Dimmer<R>` | `Option<Duration>` | `error: ReadOnlyDevice<bool>`, `brightness: OverridableDevice<f64>` (units `%`), `indicator: OverridableDevice<bool>` | Brightness settings are clamped to 0.0-100.0. |
| `ColorBulb<R>` | `Option<Duration>` | `error: ReadOnlyDevice<bool>`, `brightness: OverridableDevice<f64>` (units `%`), `color: OverridableDevice<LinSrgba<u8>>` | |
| `Weather<R>` | `WeatherConfig` | 14 `ReadOnlyDevice<f64>` sensors and `error: ReadOnlyDevice<bool>`. | See the table below. |

For the first three, the `Option<Duration>` is the override duration passed to
`add_overridable_device()`. The class registers its devices with the
`register_devices()` arguments you give it, so the instance prefix and
`subpath` are applied as usual. The struct fields are public. Use them
directly (e.g. `devices.state.report_update(true).await`).

The `Weather` fields differ slightly from the device names:

| Field | Device name | English units | Metric units |
|-------|-------------|---------------|--------------|
| `temp` | `temperature` | °F | °C |
| `dewpt` | `dewpoint` | °F | °C |
| `htidx` | `heat-index` | °F | °C |
| `wndchl` | `wind-chill` | °F | °C |
| `humidity` | `humidity` | % | % |
| `pressure` | `pressure` | inHg | hPa |
| `prec_rate` | `precip-rate` | in/hr | mm/hr |
| `prec_total` | `precip-total` | in | mm |
| `prec_last_total` | `precip-last-total` | in | mm |
| `solrad` | `solar-rad` | W/m² | W/m² |
| `uv` | `uv` | none | none |
| `wnddir` | `wind-dir` | ° | ° |
| `wndgst` | `wind-gust` | mph | km/h |
| `wndspd` | `wind-speed` | mph | km/h |
| `error` | `error` | none | none |

`WeatherConfig { units: WeatherUnits }` selects the units, where
`WeatherUnits` is `English` or `Metric`. The `Weather` struct keeps a copy in
its `units` field so the driver can request or convert its data in the right
units.

`Switch` and `Dimmer` also have two helper methods that treat their
overridable devices as one unit:

| Method | Description |
|--------|-------------|
| `report_update(&mut self, prop)` (async) | Reports each property that is `Some` in `prop`. For `Switch`, `prop` is a `SwitchProperty { state: Option<bool>, indicator: Option<bool> }`. |
| `next_setting(&mut self)` (async) | Waits for a setting on any of the devices and returns a `SwitchProperty` or `DimmerProperty` with only the changed property set. It sends the acknowledgement for you, so the driver doesn't reply. `Dimmer` clamps the brightness to 0.0-100.0 first. |

For `Dimmer`, the property type (`DimmerProperty { brightness: Option<f64>,
indicator: Option<bool> }`) isn't exported, so a driver can use
`next_setting()` and read the fields of the result but can't construct a
`DimmerProperty` to pass to `report_update()`. A driver that needs finer
control, such as one that rejects settings, should call the devices' own
methods instead, as the `tplink` and `hue` drivers do.

Wrapping classes in an enum supports several kinds of hardware with one
driver (the `tplink` driver's `Set` has `Switch` and `Dimmer` variants.)

## Values and types

### `Value`

The untyped value of a device. Every device's type maps onto one of these
variants.

| Variant | Rust type | Notes |
|---------|-----------|-------|
| `Bool(bool)` | `bool` | |
| `Int(i32)` | `i32` | 32 bits so every client language can represent it. Use `Flt` for integers beyond 32 bits (an `f64` is exact up to 52 bits.) |
| `Flt(f64)` | `f64` | |
| `Str(Arc<str>)` | `String`, `Arc<str>` | Keep strings short if they change often. |
| `Color(ColorType)` | `palette::LinSrgba<u8>` | |

`Value::is_same_type(&self, other: &Value) -> bool` is `true` when both are
the same variant, whatever the contents.

`Value` implements `Display` (strings are quoted, colors print as
`"#rrggbb"` -- plus `aa` when alpha is below 255 -- or `"#kkkkK@a"` for a
color temperature.) It implements `Deserialize` for TOML or JSON: booleans,
integers (range-checked to `i32`), floats, and strings. A string that looks
like `#RRGGBB` or `#RRGGBBAA` becomes an RGBA color. `TryFrom<&toml::Value>`
works the same way; other TOML types return `Error::TypeError`.

### `ColorType`

| Variant | Description |
|---------|-------------|
| `Rgba { color: palette::LinSrgba<u8> }` | A red/green/blue color with alpha. |
| `Ccta { kelvin: u16, a: u8 }` | A correlated color temperature, in kelvin, with alpha. |

### `ReadCompat` and `ReadWriteCompat`

These marker traits say which Rust types can be the type `T` of a device.

- `ReadCompat: Into<Value> + PartialEq + Clone + Send` -- the type can be
  reported.
- `ReadWriteCompat: ReadCompat + TryFrom<Value>` -- the type can also be
  received as a setting.

| Type | `ReadCompat` | `ReadWriteCompat` | Setting accepts |
|------|:---:|:---:|-----------------|
| `Value` | ✓ | ✓ | Anything. |
| `bool` | ✓ | ✓ | `Bool` |
| `i32` | ✓ | ✓ | `Int` |
| `i16` | ✓ | ✓ | `Int` in range, else `TypeError` |
| `u16` | ✓ | ✓ | `Int` in range, else `TypeError` |
| `f64` | ✓ | ✓ | `Flt` only. An `Int` is a `TypeError`. |
| `String`, `Arc<str>` | ✓ | ✓ | `Str` |
| `palette::LinSrgba<u8>` | ✓ | ✓ | `Color(Rgba)`. A `Ccta` color is a `TypeError`. |
| `&str` | ✓ | | -- |

Use `Value` as `T` when the type is chosen by configuration, as the `timer`
driver does; every client setting is then accepted and it's up to the driver
to check the variant (`is_same_type()`.)

### `Reading` and `DataStream`

These are mostly used by the core, backends, and clients, but they're
exported in `drmem_api::device`.

| Type | Description |
|------|-------------|
| `Reading { ts: SystemTime, value: Value }` | A value and the (UTC) time it was recorded. |
| `DataStream<T>` | `Pin<Box<dyn Stream<Item = T> + Send>>`. |

## Device names

Names are validated when created, so a value of one of these types is always
well-formed. Each segment is a non-empty run of letters, digits, and dashes
(`-`) that doesn't start or end with a dash. Colons separate segments and
aren't allowed inside one.

| Type | Description | Methods |
|------|-------------|---------|
| `Path` | Zero or more segments, e.g. `home:basement`. This is the type of an instance's prefix and of a `subpath`. | `create(&str) -> Result<Path>` splits on `:`. `with_subpath(&self, Option<&mut Path>) -> Path` returns a copy with the sub-path appended. `Display`. `TryFrom` `String`, `&String`, `&str`. `Deserialize` from a string. |
| `Base` | One segment, the last part of a device name. | `create(&str) -> Result<Base>`. `Display`. `TryFrom` `String`, `&String`, `&str`. |
| `Name` | A full device name, `path:base`. | `create(&str) -> Result<Name>` needs at least one `:`, otherwise `InvArgument`. `build(Path, Base) -> Name`. `get_path()`, `get_name()` (the base.) `Display`. `TryFrom` `String`, `&str`. |

A bad segment returns `Error::InvArgument`. Drivers rarely build these
directly: `RequestChan` combines the prefix, sub-path, and base name for you.
The most common use is a `Path` field in the configuration, for a driver that
supports a sub-path for each piece of hardware.

Names (and prefixes) don't give structure to the system, they're only a
convention. There's no notion of "parent" or "child". Clients can search for
devices by pattern, so a consistent hierarchy helps users find things.

## Errors

DrMem uses one error type, `drmem_api::Error`, and one alias,
`drmem_api::Result<T>`. It derives `Debug`, `PartialEq`, `Eq`, and `Clone`
and implements `Display`.

| Variant | Display text | Use |
|---------|--------------|-----|
| `NotFound` | "item not found" | A requested item doesn't exist. |
| `InUse` | "item is in use" | A name is already registered (internal to backends.) |
| `DeviceDefined(String)` | | The core refused to register a device name. Returned by `add_*_device()`. |
| `MissingPeer(String)` | | A channel or connection closed unexpectedly. |
| `TypeError` | "incorrect type" | A `Value` isn't the type the device needs. |
| `InvArgument(String)` | | A setting or argument is unusable. Reply to bad settings with it. |
| `BackendError(String)` | | A storage backend failed. |
| `ProtocolError(String)` | | The hardware replied with something unexpected or an error code. |
| `AuthenticationError` | "permission error" | Credentials were rejected. |
| `TimeoutError` | | The hardware didn't respond in time. |
| `OperationError(String)` | | The hardware couldn't complete the operation. |
| `ConfigError(String)` | "config error: ..." | Bad or missing configuration. |
| `ParseError(String)` | | A reply or value couldn't be parsed. |

Conversions: a failed `mpsc::Sender::send()` or a closed `oneshot` receiver
converts to `MissingPeer` (so `?` works on them), and `Infallible` converts
to any `Error`.

See [Handling Errors](DRIVER_TUTORIAL.md#handling-errors) for how a driver
should respond to each kind of failure.

## Cancel safety

A driver's `run()` usually awaits several futures at once with
`tokio::select!`. When one branch wins, the others are dropped, so it matters
which operations can be safely dropped part-way.

| Operation | Cancel-safe? |
|-----------|:---:|
| `ReadWriteDevice::next_setting()` | Yes |
| `OverridableDevice::next_setting()` | Yes |
| `OverridableDevice::report_update()` | **No.** A dropped call can leave a reading unreported. |
| Other `report_update()` and `add_*_device()` calls | Not documented as cancel-safe. |

Use `next_setting()` as a `select!` branch alongside your polling timer or
connection reads. Await `report_update()` in the body of a branch, where it
always runs to completion:

```rust
loop {
    tokio::select! {
        _ = poll_timer.tick() => {
            devices.input.report_update(read_hardware().await).await
        }
        Some((value, reply)) = devices.output.next_setting() => {
            // Apply the setting, then answer it.
            match write_hardware(value).await {
                Ok(()) => {
                    devices.output.report_update(value).await;
                    reply.ok(value)
                }
                Err(e) => reply.err(e),
            }
        }
    }
}
```

Here `output` is a `ReadWriteDevice`. For an `OverridableDevice`, the
responder is an `Option`, and the driver should poll the hardware and call
`report_update()` after applying the setting instead of reporting `value`
directly.
