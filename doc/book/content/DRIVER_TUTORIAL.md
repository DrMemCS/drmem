# Writing Device Drivers

This tutorial explains what drivers are, the rules they live by, and
how to write one. We'll build a simplified version of the `timer`
driver, which is always included in the DrMem executable. The complete
source is in `drmemd/src/driver/timer/`. The API used here is defined
in the `drmem-api` crate (`drmem-api/src/driver.rs`).

## What Is a Driver?

DrMem is a control system, but it knows nothing about light bulbs,
sump pumps, weather stations, or time servers. A *driver* is the piece
of code that bridges the gap between DrMem and the outside world. A
driver does two jobs:

- It **reports** readings from the hardware (or from software, like a
  timer).
- If the device is controllable, it **accepts settings** from a settings channel to control the hardare.

Everything else -- storing history, serving clients over GraphQL,
running logic blocks -- is done by the core of DrMem, which only sees
the high-level, logical _devices_. This means the core can treat a TP-Link
switch, a Hue bulb, and an in-memory variable identically.

A single driver can be used many times. Each `[[driver]]` entry in
`drmem.toml` starts an *instance* of the driver with its own
configuration, its own `prefix` (the path prepended to the names of its
devices), and its own set of devices. For example:

```toml
[[driver]]
name = "timer"
prefix = "basement:sump-alarm"
max_history = 1000
cfg = { millis = 5000, enabled = true, disabled = false }
```

creates the devices `basement:sump-alarm:enable` and
`basement:sump-alarm:output`.

Where do those names come from? The `timer` driver always creates the
same two devices, named `enable` and `output`. These are the driver's
*base names*; they're hard-coded in the driver and are the same for
every instance. DrMem builds each device's full name by prepending the
instance's `prefix` and a colon:

| Instance `prefix`      | Base name | Full device name              |
|------------------------|-----------|-------------------------------|
| `basement:sump-alarm`  | `enable`  | `basement:sump-alarm:enable`  |
| `basement:sump-alarm`  | `output`  | `basement:sump-alarm:output`  |
| `garage`               | `enable`  | `garage:enable`               |
| `garage`               | `output`  | `garage:output`               |

The prefix is a path, so it can have several segments separated by
colons. It's how you organize devices (by room, by function, etc.) and
how you keep two instances of the same driver from colliding: each
instance needs a unique `prefix`. Clients and logic blocks use the full
names. The driver never builds them; it registers devices using only
their base names and DrMem adds the prefix for it.

Drivers are Rust libraries that are linked into `drmemd`. The core
drivers live in `drmemd/src/driver/`; optional drivers are separate
crates under `drivers/` and are enabled with `cargo` features
(`all-drivers` enables them all.)

## What Drivers Can Do (and Can't)

A driver is an `async` task running under `tokio`, so it can do
anything an async task can do: open sockets, talk to serial ports,
make HTTP requests, spawn helper tasks, etc. That said, drivers share
the runtime with the rest of DrMem, so:

- Keep CPU usage low and never block the executor. Use async I/O.
- If your driver spawns subtasks, make sure they're cleaned up when the
  driver restarts (see [Life Cycle](#the-life-cycle-of-a-driver).) Unit
  tests that verify the resources are released are strongly encouraged.
- Never use `unsafe` code.

### Device Types

Devices only carry the five types of values defined by
`drmem_api::device::Value`:

| `Value` variant | Rust types you'd use in a driver | Notes |
|-----------------|----------------------------------|-------|
| `Bool`          | `bool`                           | On/off, true/false. |
| `Int`           | `i32` (also `i16`, `u16`)        | The core stores a signed 32-bit integer. A setting that doesn't fit in `i16`/`u16` is rejected. There is no 64-bit integer because JavaScript clients can't represent one. |
| `Flt`           | `f64`                            | Also exactly represents integers up to 52 bits. |
| `Str`           | `String`, `Arc<str>` (`&str` for read-only devices) | Keep strings short, especially if they update rapidly. Serializing big strings can starve other tasks. |
| `Color`         | `palette::LinSrgba<u8>`          | Also `ColorType::Ccta` (color temperature) via `Value`. |

If your hardware reports something more complex (a struct, an array, a
timestamp), you have to map it onto these types: break the structure
into several devices, convert times to `f64` seconds, or format the data
into a string. A driver can also use `device::Value` itself as the
device type when the type is chosen by configuration (this is how the
`timer` and `memory` drivers work.)

When a device is registered, you pick its Rust type. The handle types
described next use that type to check readings and settings.

### Device Handles

Registering a device (see [Registering Devices](#2-registering-devices-once))
returns a *handle* that the driver uses to communicate with the outside world.
There are three kinds, all in `drmem_api::driver`, and each has two generic
parameters, `<T, R>`:

- `T` is the Rust type of the device's value -- one of the types from
  the table above.
- `R` is the `Reporter`, the channel the handle uses to send readings to
  the core. The core provides it; a driver never implements `Reporter`
  and just carries `R` along as a generic parameter of its device set
  (`Set<R: Reporter>` in the examples below.)

| Handle                    | `T` must implement | Methods |
|---------------------------|--------------------|---------|
| `ReadOnlyDevice<T, R>`    | `ReadCompat`       | `report_update()` |
| `ReadWriteDevice<T, R>`   | `ReadWriteCompat`  | `report_update()`, `next_setting()`, `get_last()` |
| `OverridableDevice<T, R>` | `ReadWriteCompat`  | `report_update()`, `next_setting()`, `get_last()` |

The two traits describe how `T` maps to and from `device::Value`:

- `ReadCompat` means `T` converts *into* a `Value`. That's all a
  read-only device needs, since only the driver changes it. It's why
  `&str` is allowed there.
- `ReadWriteCompat` also requires that `T` converts *from* a `Value`
  (`TryFrom<Value>`), because settings arrive as `Value`s and have to be
  turned back into a `T`. `&str` can't do that, so settable devices use
  `String` or `Arc<str>`.

All the Rust types in the table above implement these traits, as does
`Value` itself. The handles use them to check types in both directions:

- **Readings** (driver to core): `report_update()` takes a `T`, so the
  compiler rejects a value of the wrong type. A `ReadOnlyDevice<f64, R>`
  can't be given a `bool`.
- **Settings** (client to driver): clients send an untyped `Value`. The
  handle tries to convert it to `T`. If that fails (a `Flt` sent to a
  `ReadWriteDevice<bool, R>`, or an `Int` that doesn't fit in a
  `ReadWriteDevice<i16, R>`), the handle itself replies to the client
  with `Error::TypeError` and the setting is never delivered. Your
  driver only ever sees correctly-typed values: `next_setting()` yields
  a `T` along with a `SettingResponder<T>`, and replying with
  `ok(value)` is type-checked too.
- **`T = Value`** turns the checks off: any setting is accepted and your
  driver has to inspect the variant itself. Use it only when the type is
  chosen by configuration, as the `timer` driver does for `output`.

The methods are used in [Registering Devices](#2-registering-devices-once)
(`get_last()`) and [Running](#4-running) (`report_update()` and
`next_setting()`).

### Other Constraints

- Device base names consist of letters, digits, and dashes (a dash can't
  be first or last.) The full name is `prefix:base-name`.
- A device name can only be registered once. Registering a name that is
  already in use fails and the driver won't start.
- The set of devices is fixed when the instance is registered. A driver
  can't create or remove devices while it's running.
- Most drivers receive configuration only from the `cfg` table in
  `drmem.toml`. They typically can't see other drivers' devices. The one
  exception is the `expression` driver, which calculates an expression made
  up from one or more devices' values.

## Planning a Driver

Before writing code, decide:

- What set of devices will an instance create?
- What are the type, units, and readable/settable properties of each?
- Does your hardware belong to a class of hardware that already has a
  standard set of devices? (See [Device Classes](#device-classes).)
- How should settings be interpreted? Can the hardware also be changed
  by other means (a wall switch, a phone app)?
- What goes in the configuration, and what should be a device?
- How much history should be saved? That's the user's choice through
  `max_history`, but it affects how often you should report values.

For the timer driver: a timer waits for a trigger and then becomes active
for a length of time. We need a device to represent the output of the
timer. We'll call it `output`. To trigger the timer, we'll define a
settable, boolean device called `enable`.

It's important to plan out how input signals control the device. For a
timer, should setting `enable` to `true` start timing? What if the timer is
being controlled by a periodic signal? Should multiple `true` values reset
the timer?

For the internal timer driver, it was decided that `enable` needs to go
from `false` to `true` to start the timer. If, while timing, `enable` goes
`false` and then back to `true`, the timer is reset and starts a new
cycle. When a cycle is extended this way, `output` doesn't record a new
reading.

We could make the length of the timer another settable device, but that
complicates the logic and isn't the common use-case. Instead, the length
is constant and given as a configuration parameter. Similarly, the
values of `output` while timing and not timing are configuration
parameters, which means `output` has to be a `device::Value` rather than a
specific type.

### Device Classes

If you're writing a driver for a common class of hardware, **use the
standard set of devices for that class.** Drivers for the same type of
hardware must define the same device names, with the same types and
units, so that every switch, dimmer, or bulb can be used the same way in
logic blocks and by clients. A user should be able to swap a TP-Link
dimmer for a Hue-controlled one by editing `drmem.toml`.

`drmem_api::driver::classes` defines the standard sets. Each is a type
that implements `Registrator`, so you use it as your driver's
`HardwareType` instead of registering the devices by hand:

| Class                  | Devices |
|------------------------|---------|
| `classes::Switch`      | `error` (bool, RO), `state` (bool, RW), `indicator` (bool, RW) |
| `classes::Dimmer`      | `error` (bool, RO), `brightness` (f64, %, RW; 0.0-100.0), `indicator` (bool, RW) |
| `classes::ColorBulb`   | `error` (bool, RO), `brightness` (f64, %, RW), `color` (color, RW) |
| `classes::Weather`     | `temperature`, `humidity`, `pressure`, `wind-speed`, `solar-rad`, `error`, ... (all RO; the units follow `WeatherConfig`) |

Notice that every class has an `error` device. It's `true` when the
driver can't communicate with the hardware. Drivers for hardware that
can fail should follow that convention even when they aren't using a
class (the `ntp`, `sump`, and `weather-wu` drivers do.)

The `Switch`, `Dimmer`, and `ColorBulb` classes register their settable
devices as *overridable* devices. These are for hardware that can be controlled both by DrMem and
by someone else (e.g. a person using the wall switch or a phone app.) The
driver reports every polled reading with `report_update()`; the device
decides whether a reading means someone overrode DrMem's setting. An
override lasts for a duration chosen by the driver's configuration
(`Config = Option<Duration>`), after which DrMem reasserts its setting.
If your hardware is a common class that needs different devices,
consider adding or extending a class in `drmem-api` instead of
registering private device names in your driver.

A driver can also support several kinds of hardware with one set of
code by wrapping the classes in an enum. The `tplink` driver, for
instance, supports switches, outlets, and dimmers; its `Set` type
(`drivers/drmem-drv-tplink/src/device.rs`) selects `classes::Switch` or
`classes::Dimmer` based on the `type` configuration parameter.

## The Life Cycle of a Driver

An instance of a driver goes through distinct phases. Keeping them
straight is the key to writing a correct driver. The `driver::API` and
`driver::Registrator` traits map directly onto them:

```text
 config      TryFrom<DriverConfig>    parse and validate the `cfg` table
   |
   v
 register    Registrator::register_devices()      once per instance
   |
   v
 create      API::create_instance()     once per (re)start
   |
   v
 run         API::run()                 runs until it fails
   |  (error / panic)
   +--> log, delay (5 s, doubling to 10 min), reset_state(), back to `create`
```

### 1. Configuration

The `cfg` table from `drmem.toml` is delivered as a `DriverConfig`. You
define a `Config` type and implement `TryFrom<DriverConfig>` for it.
The easiest way is to derive `serde::Deserialize` and call
`parse_into()`:

```rust
use drmem_api::{device, driver, Error};

#[derive(serde::Deserialize)]
pub struct Params {
    pub millis: u64,
    pub disabled: device::Value,
    pub enabled: device::Value,
}

impl TryFrom<driver::DriverConfig> for Params {
    type Error = Error;

    fn try_from(cfg: driver::DriverConfig) -> Result<Self, Error> {
        cfg.parse_into()
    }
}
```

Use `Option<T>` for optional parameters and apply the defaults in
`create_instance()`. A driver that takes no configuration can use `()`
as its `Config` type.

If the configuration is wrong, the instance is never started: the error
is logged and the driver is not retried (a retry would fail the same
way.) Report a bad `drmem.toml` loudly with `Error::ConfigError`.

### 2. Registering Devices (once)

`Registrator::register_devices()` is called **once** for each instance,
before it starts. It creates the devices and returns a struct that holds
the device handles. We'll refer to this struct as the *device set*.

```rust
use drmem_api::{
    device::{Path, Value},
    driver::{self, Reporter, ResettableState},
    Result,
};

use super::config;

pub struct Set<R: Reporter> {
    pub d_output: driver::ReadOnlyDevice<Value, R>,
    pub d_enable: driver::ReadWriteDevice<bool, R>,
}

impl<R: Reporter> driver::Registrator<R> for Set<R> {
    type Config = config::Params;

    async fn register_devices(
        core: &mut driver::RequestChan<R>,
        subpath: Option<&Path>,
        _cfg: &Self::Config,
        max_history: Option<usize>,
    ) -> Result<Self> {
        let d_output = core
            .add_ro_device("output", subpath, None, max_history)
            .await?;
        let d_enable = core
            .add_rw_device("enable", subpath, None, max_history)
            .await?;

        Ok(Set { d_output, d_enable })
    }
}

impl<R: Reporter> ResettableState for Set<R> {}
```

`RequestChan` offers three ways to register a device:

| Method                    | Handle                   | Use for |
|---------------------------|--------------------------|---------|
| `add_ro_device()`         | `ReadOnlyDevice<T, R>`   | Values that only the driver changes (sensors, status). |
| `add_rw_device()`         | `ReadWriteDevice<T, R>`  | Values that are only changed by DrMem settings (a timer's `enable`, a memory variable.) |
| `add_overridable_device()`| `OverridableDevice<T, R>`| Hardware that can also be changed outside of DrMem (smart bulbs, switches.) |

The parameters are the base name, the optional sub-path, optional units
(a string like `"%"` or `"W/m²"`), and the `max_history` hint.
(`add_overridable_device()` also takes the override duration.) The
value type `T` isn't passed explicitly. It's inferred from the field
types of the device set, so declaring a field as
`ReadWriteDevice<bool, R>` is how you make `enable` a boolean device.

The instance's `prefix` is added automatically: a device registered
with the base name `"output"` on an instance with the prefix
`basement:sump-alarm` is named `basement:sump-alarm:output`. If a
sub-path is given, it goes between the two (`prefix:subpath:base-name`),
which lets a driver that manages several pieces of hardware keep each
piece's devices together (the `hue` driver does this for each light.)

Some things to keep in mind:

- Registration happens once. The device handles you create are kept
  across driver restarts, so clients holding references to the devices
  aren't disturbed when the driver fails and is restarted.
- Only register devices here. Don't open sockets or talk to the hardware;
  that's what `create_instance()` is for. The configuration is available
  so you can vary *which* devices are created or their units (the
  `weather` class picks units from its config; `tplink` picks a class.)
- If a registration fails (for example, the name is in use), the instance
  doesn't start.
- Settable devices remember their last value. If DrMem is built with
  persistent storage, `ReadWriteDevice::get_last()` returns the value
  saved before DrMem last stopped (otherwise `None`.) Use it to restore
  the state of the hardware. For overridable devices this is handled for
  you: the saved value becomes the setting that DrMem reasserts.
- `ResettableState` is called when the driver restarts. The default
  implementation does nothing. A set containing overridable devices
  should forward the call to them (see `tplink`'s `Set`), so the
  devices re-sync with the hardware after a restart.

### 3. Creating an Instance

`API::create_instance()` receives the validated configuration and
returns the driver's own state. This is the place to:

- convert configuration parameters into the forms the driver needs
  (durations, parsed addresses, etc.)
- validate things that `serde` can't, and
- create "persistent resources" such as an HTTP client.

```rust
pub struct Instance {
    state: TimerState,
    active_value: Value,
    inactive_value: Value,
    millis: Duration,
}

impl Instance {
    pub const NAME: &'static str = "timer";
    pub const SUMMARY: &'static str =
        "Activates an output for a length of time.";
    pub const DESCRIPTION: &'static str = include_str!("drv_timer.md");
    // ...
}

impl<R: Reporter> driver::API<R> for Instance {
    type Config = config::Params;
    type HardwareType = device::Set<R>;

    async fn create_instance(cfg: &Self::Config) -> Result<Box<Self>> {
        Ok(Box::new(Instance::new(
            cfg.enabled.clone(),
            cfg.disabled.clone(),
            Duration::from_millis(cfg.millis),
        )))
    }

    // ...
}
```

`NAME` is the name used in the `name` field of `[[driver]]`, `SUMMARY` is
the one-line description shown in driver listings, and `DESCRIPTION` is
the long documentation (conventionally the crate's `README.md`, or a
`drv_*.md` file for the core drivers) describing the configuration and
devices.

`create_instance()` is called again each time the driver restarts, so
it must not assume it's only called once. If you'd rather retry the
connection to the hardware inside `run()`, don't make it here. But if the
instance can't be created (bad credentials, an unusable parameter,
etc.), return an error and DrMem will log it and retry later.

### 4. Running

`API::run()` is the body of the driver. It's handed `&mut self` and the
device set. It returns `Infallible`: it must never return.

Typically a driver sets up a `loop {}` around `tokio::select!` to wait for
whichever of several futures completes first. The usual events are:

- a setting arrived on a settable device (`next_setting().await`),
- a timer expired or it's time to poll the hardware, or
- the hardware sent a message.

The first thing `run()` should do is report initial values so the devices
have readings. For the timer:

```rust
async fn run(&mut self, devices: &mut Self::HardwareType) -> Infallible {
    let mut timeout = time::Instant::now();

    // Initialize the reported state of the timer.

    devices.d_enable.report_update(false).await;
    devices.d_output.report_update(self.inactive_value.clone()).await;

    loop {
        tokio::select! {
            // While timing, wait for the end of the cycle.

            _ = time::sleep_until(timeout), if self.timing() => {
                self.time_expired();
                devices
                    .d_output
                    .report_update(self.inactive_value.clone())
                    .await;
            }

            // Always listen for settings.

            Some((b, reply)) = devices.d_enable.next_setting() => {
                let (out, tmo) = self.update_state(b);

                reply.ok(b);

                if let Some(tmo) = tmo {
                    timeout = tmo
                }

                devices.d_enable.report_update(b).await;

                if let Some(out) = out {
                    devices.d_output.report_update(out).await;
                }
            }
        }
    }
}
```

The timer's logic is a small state machine (`TimerState`) in
`Instance::update_state()`. Keeping the decision-making in plain,
synchronous methods like this makes it easy to unit test without needing
a running core. The tests at the bottom of `timer/driver.rs` exercise
every state transition.

Points about the loop:

- **Reporting**: `report_update()` publishes a new reading. Report a
  value when it's new information; the core stores it and notifies
  clients. A settable device must also *report* the new value after
  applying a setting -- accepting a setting and reporting are separate
  steps. (Overridable devices only write changed values to storage for
  you.)
- **Settings**: `next_setting()` yields the value and a responder. You
  must answer every setting by calling `reply.ok(value)` (the value
  that was actually applied -- it may differ from the one requested,
  e.g. clamped) or `reply.err(error)`. A client is waiting for the reply.
  For overridable devices the responder is an `Option` because a setting
  that DrMem reasserts after an override has no client waiting.
- **Cancel safety**: `select!` may drop the other branches' futures when
  one completes. `next_setting()` is cancel-safe. Be careful with
  futures you write yourself.
- **`None` from `next_setting()`**: the pattern `Some(..) = ...` disables
  the branch if the stream ends. The core holds a handle to every device,
  so this shouldn't happen while DrMem is running.
- **Polling hardware**: for hardware you must poll, add a
  `tokio::time::interval` (or `sleep`) branch. After applying a setting
  to an overridable device, poll the hardware immediately and report the
  result.
- **Settings while disconnected**: if your driver is waiting to reconnect, keep
  draining `next_setting()` and reply with `err` (or `ok` for
  overridable devices; the setting is remembered) so clients aren't left
  waiting. The `tplink` driver does this in its `pause_as_*` methods.

## Handling Errors

DrMem uses a single error type, `drmem_api::Error`. Map the errors from
your hardware or libraries onto one of its variants rather than adding
a driver-specific type. The most useful are:

| Variant                    | Typical use |
|----------------------------|-------------|
| `ConfigError(String)`      | Bad or missing configuration parameter. |
| `InvArgument(String)`      | A setting has a value the hardware can't use. |
| `TimeoutError`             | The hardware didn't respond in time. |
| `MissingPeer(String)`      | A connection or channel closed unexpectedly. |
| `ProtocolError(String)`    | The hardware replied with something unexpected or an error code. |
| `OperationError(String)`   | The hardware couldn't complete the operation. |
| `ParseError(String)`       | A reply or value couldn't be parsed. |
| `AuthenticationError`      | Credentials were rejected. |

The right response to an error depends on the phase and its severity:

- **Bad configuration** (`TryFrom<DriverConfig>` or `register_devices()`
  fails): the instance isn't started and the problem is logged. Fix
  `drmem.toml` and restart DrMem.
- **Can't create the instance** (`create_instance()` returns `Err`): the
  error is logged and DrMem waits and retries, starting at 5 seconds
  and doubling up to 10 minutes between attempts.
- **Bad setting from a client**: answer with `reply.err(Error::InvArgument(..))`.
  The client gets the error, and the driver keeps running. A
  setting of the wrong *type* never reaches the driver -- DrMem rejects it.
- **Transient hardware problems** (connection refused, timeout, a bad
  reply): handle these inside `run()`. Log them, set the `error` device
  to `true`, wait, and retry. Set `error` back to `false` once
  communication is restored. Only report the `error` device when its
  value changes (see `sync_error_state()` in the `tplink` driver) and
  log with `tracing` (`error!`, `warn!`, `info!`, `debug!`) so problems show
  up in the log.
- **Severe or unrecoverable problems**: `run()` can't return, so call
  `panic!()`. The driver manager catches the panic, logs it, waits
  (same back-off as above), calls `reset_state()` on the device set, and
  starts over with `create_instance()` and `run()`.

Prefer handling expected failures yourself (so the `error` device reflects
reality and the hardware reconnects promptly) and reserve panics for
the "this should never happen" cases.

## Time-of-Day and Solar Data

Many automations depend on the time of day or the position of the sun.
DrMem tracks both: the core runs a time-of-day task (UTC and local time)
and a solar task (the sun's elevation, azimuth, right ascension, and
declination, computed from the `latitude` and `longitude` in
`drmem.toml`.) These values are not passed to drivers. They're delivered to
**logic blocks**, which reference them in expressions, such as
`{local:hour}` and `{solar:alt}`. See [Logic Node Grammar](LN_GRAMMAR.md) for the list
of variables.

That shapes how to design a driver:

- Don't build schedules or sunrise/sunset behavior into a driver. Report
  the hardware's state and accept settings; let a logic block decide
  *when* to send them. This keeps drivers reusable and the schedule
  visible in `drmem.toml`.
- If your driver truly needs wall-clock time (for instance, to timestamp
  data from a remote service), use `chrono` or `tokio::time` directly.
  If it needs the sun's position, take the location in the driver's `cfg`
  rather than assuming the top-level `latitude` and `longitude` are
  available.

## Putting It Together

### Create the Driver Module

A driver is split into small modules. The core drivers each have a
directory with the same layout (and the optional drivers are the same,
just in their own crate with a `lib.rs`):

```text
timer.rs          declares the modules and re-exports `Instance`
timer/config.rs   the configuration (`Params`) and its `TryFrom<DriverConfig>`
timer/device.rs   the device set (`Set`) and its `Registrator`
timer/driver.rs   `Instance`, the `API` implementation, and tests
timer/drv_timer.md  the long description shown to users
```

The top-level file is just:

```rust
mod config;
mod device;
mod driver;

pub use driver::Instance;
```

### Add the Driver to DrMem

A core driver is added to the table in `DriverDb::create()` in
`drmemd/src/driver.rs`:

```rust
{
    use timer::Instance;

    table.insert(
        Instance::NAME.into(),
        (
            Instance::SUMMARY,
            Instance::DESCRIPTION,
            manage_instance::<Instance, R>,
        ),
    );
}
```

(and `mod timer;` at the top of that file.) `manage_instance` is a generic
function, so the compiler generates the code that parses the
configuration, registers the devices, and supervises the instance
for your types.

An optional driver is a crate in `drivers/` (the workspace picks up
`drivers/*` automatically.) It depends on `drmem-api` and `tokio`, exports
`Instance` from `lib.rs`, and is wired into `drmemd` as an optional
dependency with a feature:

```toml
# drmemd/Cargo.toml
[dependencies.drmem-drv-mydevice]
path = "../drivers/drmem-drv-mydevice"
version = "0.1"
optional = true

[features]
all-drivers = [..., "drmem-drv-mydevice"]
```

and registered in `DriverDb::create()` behind
`#[cfg(feature = "drmem-drv-mydevice")]`, just like the existing optional
drivers.

### Test It

Build with the driver enabled and add an instance to `drmem.toml`:

```text
cargo build --features simple-backend,all-drivers,graphql
```

Also write unit tests. Put the decision logic in methods that don't need
a core (like `update_state()`), and test configuration parsing with
`toml` strings (see `drmemd/src/driver/memory/config.rs`). To test
the `run()` loop, you can implement `Reporter` with a channel and
create devices directly with `ReadWriteDevice::new()`, as the `memory`
driver's tests do.

## Checklist

- [ ] Devices follow the standard class for the hardware, if there is one.
- [ ] An `error` device reports communication problems.
- [ ] Configuration errors return `Error::ConfigError`.
- [ ] Devices are registered in `register_devices()` only; resources are
      created in `create_instance()`.
- [ ] `run()` never returns, reports initial values, and replies to every
      setting.
- [ ] Transient errors are handled in `run()`; `panic!()` is only for the
      truly unrecoverable.
- [ ] `NAME`, `SUMMARY`, and `DESCRIPTION` are provided and the driver is
      registered in `DriverDb::create()`.
- [ ] Decision logic has unit tests, and the driver has documentation.
