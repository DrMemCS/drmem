# Tutorial: The Basics

This tutorial introduces the fundamental concepts of DrMem: building `drmemd`, configuring a driver, and using a GraphQL client to browse, monitor, and control devices. The later tutorials build on this one to show how DrMem can control devices unattended:

1. **The Basics** (this tutorial)
2. [Logic Blocks](TUTORIAL2.md)
3. [Time, Sun, and Chaining Blocks](TUTORIAL3.md)
4. [Building Blocks: the Internal Drivers](TUTORIAL4.md)
5. [Templates: Many Instances from One Definition](TUTORIAL5.md)

For this tutorial we'll build a very simple instance of `drmemd`. We'll use the simple backend, no external drivers, and include the GraphQL interface. The simple backend doesn't archive device data and the internal drivers don't talk to any hardware, so you don't need to purchase anything to try things out.

This tutorial is based on v0.7.

## Some Terminology

A few terms are used throughout the tutorials:

- A **driver** is a piece of software that talks to some resource (hardware, a web service, or even just memory) and presents it to DrMem as a set of devices.
- A **device** is a named value. A device has a type (boolean, integer, float, string, or color), a current value, and a timestamp of when the value last changed. Devices are either read-only or *settable*.
- A **device name** is a path of segments separated by colons, like `demo-timer:output`. The last segment is the device's base name and everything before it is its path.
- A **logic block** is a small program, defined in the configuration file, which reads devices, evaluates expressions, and sets other devices.
- The **backend** stores device values. The simple backend only remembers the latest value of each device; the redis backend keeps a history.

## Build `drmemd`

The first step is building the executable. At the moment, we don't have pre-built executables. The main reason is that each installation has different requirements and `drmemd` is built with a set of drivers linked in[^1].

[^1]: There is an open issue to research whether we could use shared libraries for drivers and dynamically load them. Until this happens, `drmemd` will probably need to be built by the end-user.

The features you pick when building determine what the executable can do:

| Feature          | Meaning                                                                                       |
|------------------|-----------------------------------------------------------------------------------------------|
| `simple-backend` | Stores only the latest value of each device. One of the two backends must be selected.        |
| `redis-backend`  | Stores device history in a redis server. (Implies `graphql`.)                                 |
| `graphql`        | Adds the GraphQL interface used in these tutorials.                                           |
| `graphiql`       | Adds a browser-based GraphQL client to `drmemd` itself. (Implies `graphql`.)                  |
| `all-drivers`    | Links in the external drivers (Hue, NTP, sump pump, TP-Link, Weather Underground.)            |

Seven small, useful drivers (`timer`, `memory`, `latch`, `counter`, `cycle`, `map`, and `integrate`) are *always* built in. We'll use them in these tutorials.

For the tutorials, we'll use `simple-backend`, `graphql`, and `graphiql`. The `graphiql` feature gives you a GraphQL client without having to download one. (The [Installing](INSTALLING.md) chapter describes all the build options in detail.)

### Building from source

The tutorials describe the current source, so build from a clone of the repository rather than from the (older) release on crates.io. You need [Rust](https://rustup.rs) installed. Then download and build the executable:

```shell
$ git clone https://github.com/DrMemCS/drmem.git
$ cd drmem
$ cargo build --features simple-backend,graphql,graphiql
```

This builds the debug version which is found at `target/debug/drmemd`. If you want to build a release version, use `cargo build --release --features simple-backend,graphql,graphiql` and use the executable built at `target/release/drmemd`. Building the release takes a while, but it builds a much smaller (and faster) executable.

## Configure

`drmemd` looks for configuration information in a `drmem.toml` file. It looks in these places, in order, and uses the first one it finds:

1. `./drmem.toml` (the current directory)
2. `$HOME/.drmem.toml` (note the leading period)
3. `/usr/local/etc/drmem.toml`
4. `/usr/pkg/etc/drmem.toml`
5. `/etc/drmem.toml`

For this tutorial, we'll simply store it in the current directory. The configuration file is read once, when `drmemd` starts, so you need to restart `drmemd` after any change. (All the details are in the [Configuration](CONFIGURATION.md) chapter.)

Several small, useful drivers are always available so we'll use one of them. Create the file `drmem.toml` with the following contents:

```toml
latitude = 41.88
longitude = -87.63

[[driver]]
name = "timer"
prefix = "demo-timer"
cfg = { millis = 5000, disabled = false, enabled = true }
```

The **latitude** and **longitude** are required whenever there is a configuration file. DrMem uses them to calculate the position of the sun (which we'll use in a later tutorial.) Use decimal degrees: north latitudes and east longitudes are positive. (The values above are Chicago; replace them with your own.) If you leave them out, `drmemd` will complain about a missing field and exit.

The `[[driver]]` section creates an instance of a driver. The double brackets mean you can have many `[[driver]]` sections -- one for each instance you want.

The **name** parameter specifies which driver we're using for this instance. In this case, we're using the `timer` driver, which implements a one-shot timer. The timer driver creates two devices: `enable` and `output`. The `output` device is read-only and reflects the state of the timer. The `enable` device is readable and settable. Any time it goes from a `false` to `true` transition (via settings), the timer output becomes active and stays active for the time specified by the **millis** configuration parameter.

The **prefix** parameter specifies the path to be prepended to the device names created by this driver. For this configuration, the two devices will be named `demo-timer:enable` and `demo-timer:output`. Multiple `[[driver]]` sections can use the `timer` driver to make many timer devices, but different prefixes need to be specified so all the created devices have unique names.

Each driver has a **cfg** parameter which contains configuration information specific to the driver. Each driver's documentation specifies what parameters are needed. For timers, we specify the length of its active time using the `millis` parameter (in this example, 5 seconds.) The `enabled` parameter specifies the value of the `output` device while the timer is active and `disabled` specifies the value of the `output` when it's inactive. They are both booleans here, but they could be any type -- as long as both have the same type.

## Run `drmemd`

Run the `drmemd` executable from the directory that holds `drmem.toml`. (If you didn't install it, give the path to the built executable, e.g. `../drmem/target/debug/drmemd -v`.) By default it only logs warnings and errors so it'll appear to do nothing. (You may see two warnings, "no remaining clients ... terminating". They're harmless; they say that no logic block needs the time-of-day or solar services so those tasks shut down.) Use `-v` to have it log what it's doing:

```shell
$ drmemd -v
```

You'll see it start the driver and the GraphQL server. (Use `-vv` or `-vvv` if you want even more detail.) The GraphQL server listens on port 3000. Leave `drmemd` running in its terminal. Use control-C to stop it when you're done.

If you want to check that DrMem is reading your configuration the way you expect, `drmemd --print-config` displays the configuration and exits instead of running.

## Interacting via GraphQL

When the `graphql` feature is used, `drmemd` provides a GraphQL API so you can use GraphQL clients to interact with DrMem. There are free GraphQL clients available, which provide a low-level interface. Ambitious users can write web or mobile apps with GraphQL client libraries to control and browse `drmemd` devices. All modern programming languages have a GraphQL client library.

`drmemd` exposes three URLs:

| URL                              | Purpose                                                      |
|----------------------------------|--------------------------------------------------------------|
| `http://MACHINE:3000/drmem`      | A browser-based client. (Only present with the `graphiql` feature.) |
| `http://MACHINE:3000/drmem/q`    | Queries and mutations. Clients send these as HTTP requests.  |
| `ws://MACHINE:3000/drmem/s`      | Subscriptions. Clients use a websocket for these.            |

Replace `MACHINE` with the name or address of the machine running DrMem. If you can't connect from another computer, you may have to open port 3000 in your firewall.

### Using the built-in client

If you built `drmemd` with the `graphiql` feature, open `http://MACHINE:3000/drmem` in your browser. You'll see an environment where you can enter GraphQL requests, press the "play" button, and see the results. (The page loads its scripts from a public content-delivery network, so the browser needs Internet access.) The documentation explorer (the book icon) shows documentation built into DrMem which describes the available queries, their arguments, and the form of the responses. Take a moment to peruse the docs.

### Using another client

You can also use any GraphQL client application or browser extension. When it asks for the server's URL, use `http://MACHINE:3000/drmem/q`. If the client has a separate setting for subscriptions, use `ws://MACHINE:3000/drmem/s`. (The author has had success with the Altair client.)

### Using `curl`

You can even use `curl` for queries and mutations. The request is a JSON object with a `query` field:

```shell
$ curl -s -X POST http://localhost:3000/drmem/q \
    -H 'content-type: application/json' \
    -d '{"query": "{ driverInfo { name } }"}'
```

`curl` can't do subscriptions, though, so you'll need a real client for the "Getting Device Readings" section.

## Driver Information

The first query we'll use is one which shows the drivers which are available in the running instance of DrMem. In the query editor, enter:

```graphql
query {
  driverInfo {
    name
    summary
  }
}
```

and then press the "play" button. The results pane should show a list of available drivers, including their name and a summary of what the driver does. The "docs" show that the `DriverInfo` reply also includes a "description" field. If you add that to the query, you'll get the associated description of the driver (in Markdown format, so it's not easy to read in this environment.) It describes the driver's configuration parameters and the devices it creates.

The `driverInfo` query takes an optional `name` argument. If provided, only the matching driver is returned (or an error if there is no such driver):

```graphql
query {
  driverInfo(name: "timer") {
    description
  }
}
```

Notice that GraphQL only returns the fields you ask for. This is a pattern throughout the API.

## Device Information

There's also a query which returns information about the devices you defined in your configuration file. In the query editor, enter:

```graphql
query {
  deviceInfo {
    deviceName
    units
    settable
    driver {
      name
    }
    history {
      totalPoints
      lastPoint {
        stamp
        boolValue
      }
    }
  }
}
```

The result should be a list of two devices, both from the `timer` driver. The `deviceName` field shows the names. `units` is `null` because boolean devices typically don't have engineering units associated with them. `settable` indicates whether you can change the device. `driver` contains information about the driver that implements the device. `history` describes what the backend has stored for the device: how many readings (`totalPoints`) and the oldest (`firstPoint`) and latest (`lastPoint`) readings. With the simple backend, you'll only ever see one point.

A reading has a `stamp` and one value field that matches the device's type: `boolValue`, `intValue`, `floatValue`, `stringValue`, or `colorValue`. The fields for the other types are `null`. Since `lastPoint` is `null` when a device hasn't reported a value yet, don't be surprised when you see that with some devices.

The `deviceInfo` query takes two optional arguments which filter the results: `pattern` reduces the returned set to only devices whose name matches the pattern and `settable` only returns devices whose "settable" field matches the value of this argument. The pattern uses "glob" syntax: `?` matches a single character, `*` matches any number of characters within a path segment, and `**` matches any number of segments. For example:

```graphql
query {
  deviceInfo(pattern: "demo-timer:*", settable: true) {
    deviceName
  }
}
```

returns only `demo-timer:enable`. The order of the devices in the result isn't specified.

## Getting Device Readings

If client applications are interested in the changing values of a device, they can use the `monitorDevice` subscription. A subscription returns a stream of results until the client closes the connection. DrMem devices only return data when their value changes so a subscription may seem "stuck" or "hung" but as long as the connection is there, you can assume there haven't been any updates to the device.

Let's monitor the output of `demo-timer:output`. In the query panel, enter:

```graphql
subscription {
  monitorDevice(device: "demo-timer:output") {
    device
    stamp
    boolValue
  }
}
```

Monitoring a device always returns the current value along with the timestamp when it occurred. Then it waits for further updates. We can see these changes in the next section. (`monitorDevice` also accepts an optional `range` argument with a `start` and `end` time. It's meant for backends which keep history, so it isn't useful with the simple backend.)

## Setting a Device

For a timer device, when the `enable` device goes from `false` to `true`, the timer starts timing.

Put the current browser window, which is monitoring the `output` device, aside and open another browser window. Connect to DrMem using the same URL as before. In this window, we're going to set the timer's `enable` device to true so it begins timing.

Enter this query:

```graphql
mutation {
  setDevice(name: "demo-timer:enable", value: { bool: true }) {
    device
    stamp
    boolValue
  }
}
```

A "mutation" is a request that changes something. `setDevice` takes the name of a device and a `value`. The reply is the reading that was accepted, so you have to ask for some of its fields (the same ones used in the subscription.)

When you execute this query, you'll see the timer output goes immediately to true and, after 5 seconds, goes back to false. To start the timer again, you first have to set the `enable` device to false before setting it to true.

The `value` argument has one field for each type of device. **Exactly one** field must be given:

| Field   | Device type | Example                          |
|---------|-------------|----------------------------------|
| `bool`  | boolean     | `{ bool: true }`                 |
| `int`   | integer     | `{ int: 5 }`                     |
| `flt`   | float       | `{ flt: 98.6 }`                  |
| `str`   | string      | `{ str: "hello" }`               |
| `color` | color       | `{ color: [255, 128, 0] }` (red, green, blue) or `{ color: [255, 128, 0, 128] }` (with alpha) |

The type must match the type of the device. If you send an integer to a boolean device, for example, DrMem replies with an error and the device isn't changed:

```graphql
mutation {
  setDevice(name: "demo-timer:enable", value: { int: 1 }) {
    stamp
  }
}
```

Trying to set a device that isn't settable (like `demo-timer:output`) or doesn't exist also returns an error.

GraphQL allows you to chain mutations, but you have to add "alias" labels so results can be matched with the request. The mutations are executed in order. Try this:

```graphql
mutation {
  set_false: setDevice(name: "demo-timer:enable", value: { bool: false }) {
    boolValue
  }
  set_true: setDevice(name: "demo-timer:enable", value: { bool: true }) {
    boolValue
  }
}
```

Now each time you run this double query, the timer resets; the first mutation sets the `enable` device to `false` and the second to `true`. The timer driver only reports *changes* to `output` so, if you reset it before it times out, you'll see `output` change to false 5 seconds after the *last* reset. In other words, the timer driver won't issue two `true` or two `false` values.

## Summary

This tutorial shows how the GraphQL interface can be used to query configuration information, receive updates to devices, and set devices to new values (i.e. control devices.) You can use your favorite language to interact with DrMem.

In [Tutorial 2](TUTORIAL2.md), we'll explore a more advanced feature of DrMem: logic blocks, which let DrMem control devices on its own.
