# Storage Backends

The storage backend is the part of DrMem that holds device values. When
a driver reports a reading, the backend records it and passes it on to
everything that's watching the device: GraphQL clients and logic
blocks. When a client changes a setting, the backend routes it to the
driver.

You choose the backend when you build `drmemd`, using exactly one of
the `simple-backend` or `redis-backend` features (see
[Installing](INSTALLING.md)). It can't be changed at run time, but your
drivers and logic blocks don't depend on the choice. If you change your
mind, rebuild `drmemd` with the other feature.

|                                   | Simple                       | Redis                              |
|-----------------------------------|------------------------------|------------------------------------|
| External requirements             | None                         | Redis server (5.0 or newer)        |
| Backend configuration             | None                         | Optional `[backend]` table         |
| Values kept per device            | Latest only                  | A history, sized by `max_history`  |
| Values survive a `drmemd` restart | No                           | Yes                                |
| Update latency                    | Lowest                       | Slightly higher                    |
| Requires the `graphql` feature    | No                           | Yes                                |

## Simple

The "simple" backend is implemented 100% within `drmemd`. It keeps
the latest reading of each device in memory and nothing else.

The simple backend has these benefits:

- **Nothing to install or configure.** There's no server to run, secure,
  or back up, and no `[backend]` table in `drmem.toml`. This makes it a
  good choice for trying DrMem out, for the tutorials, and for small
  systems such as a headless controller on a Raspberry Pi.
- **Extremely fast.** GraphQL clients and logic blocks tap directly into
  the devices' update channels, so when a device reports a new value,
  everything watching it is notified immediately, with no network
  round trip.
- **Small and predictable footprint.** Only one reading is stored per
  device, so memory use doesn't grow over time and the `max_history`
  setting is ignored.
- **Fewer ways to fail.** Without an external database, there's no
  connection that can drop and no server that has to be running before
  `drmemd` starts.
- **No GraphQL requirement.** The simple backend works in a build that
  has no client interface at all, for installations that only run
  drivers and logic blocks.
- **A clean slate on each start.** Every run starts from a known state,
  which is handy while you're developing drivers or logic blocks.

It also has some limits you should know about:

- Nothing is saved when `drmemd` stops. After a restart, a device has no
  "current value" until its driver reports one, and a settable device
  (such as a `memory` driver variable) starts from its initial state
  rather than where it left off.
- There's no history. The `history` field of a GraphQL device query
  never shows more than one point, and `monitorDevice` has no past
  readings to return for its `range` argument.
- A client that can't keep up with a rapidly-updating device may miss
  some intermediate readings. DrMem logs a warning when this happens.

## Redis

The Redis backend writes each reading to a Redis server, which
preserves the device's history. DrMem stores each device's readings in
a Redis stream (the key `<device-name>#hist`) and the device's
meta-information, such as its units and the driver that owns it, in a
hash (the key `<device-name>#info`).

The Redis backend has these benefits:

- **Device history.** Each device retains a limited history of its
  readings. When you configure an instance of a driver, you can use
  `max_history` to specify how many readings to keep for each of its
  devices. Clients can ask for the readings in a time range (the
  `range` argument of `monitorDevice`), and a device query shows how
  many points are stored and when the first and last occurred. This
  allows graphs, debugging ("what happened last night?"), and
  analysis after the fact.
- **State survives restarts.** After `drmemd` stops and starts again,
  devices still have their last values. Settable devices get their saved
  value back when they're registered, so a driver can restore the state
  of its hardware, and an overridable device (a smart bulb, for
  instance) reasserts the last setting it was given. The internal
  `memory` driver uses this to keep its variables across restarts.
- **Standard tools.** Since the data lives in an ordinary Redis server,
  you can back it up, replicate it, or inspect it with the usual Redis
  tools. (Numbers, colors, and booleans are stored in a compact,
  type-tagged binary form, so they need to be decoded when read outside
  of DrMem.) How long the data survives a Redis restart depends on how
  you configured Redis' own persistence.
- **Storage can be elsewhere.** The server doesn't have to run on the same
  computer as `drmemd`. Set `addr` in the `[backend]` table to use a
  server on another machine.
- **Separate databases.** Redis supports multiple databases, and the
  `dbn` field selects which one DrMem uses. You can try out changes
  without disturbing the data you're archiving. (Debug builds use
  database 1 by default and release builds use database 0.)

And these trade-offs:

- **You need a Redis server.** It must be version 5.0 or newer (DrMem
  uses Redis streams) and running when `drmemd` starts. The `redis-backend`
  feature also builds in the GraphQL interface.
- **Higher latency.** GraphQL clients and logic blocks get device updates
  through Redis transactions rather than directly from `drmemd`. Each
  active monitor of a device (a GraphQL subscription or a logic block
  input) uses its own connection to the server.
- **Security is limited.** DrMem doesn't support Redis passwords or TLS,
  and `addr` must be an IP address and port, so use a server on the same
  machine or on a network you trust.
- **Set `max_history`.** It's only a hint, and Redis trims the history
  approximately, so a device may hold somewhat more readings than you
  asked for. If a driver doesn't specify `max_history`, DrMem doesn't
  trim its devices' histories at all and they grow without bound.
  Choose a size that matches how often the device updates and how far
  back you want to look.

NOTE: Even though the Redis backend is slower than the simple backend,
don't write it off as unusable. The author's DrMem configuration uses
the Redis backend. When multiple devices are updated, the timestamps
are all within a millisecond of each other. Redis is very fast and the
benefits of having device history outweigh the extra latency that
Redis adds.

See [Installing](INSTALLING.md) for how to set up a Redis server and
[Configuration](CONFIGURATION.md) for the `[backend]` table and
`max_history`.

## Which One Should I Use?

- Use **simple** if you're learning DrMem, you only care about the
  current state of your devices, you want the fewest moving parts, or
  you're running on a small machine and don't want to host a database.
- Use **Redis** if you want to look at what your devices did in the
  past, you want devices to remember their state across restarts, or you
  want to use other tools with your data.
