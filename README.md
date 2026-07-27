# waxyy

A mood-driven pixel-art record player, written in Rust.

The supplied 1196 × 1200 artwork is embedded as the authoritative interface
layer and displayed by Ratatui through Kitty's graphics protocol. Dynamic
elements are composited at fixed reference-image coordinates, so resizing the
terminal cannot change the turntable's proportions. Five palettes recolor the scene:
Calm, Focused, Energetic, Passionate, and Fever Dream.

## BETA VISUALS

Visuals are in beta and subject to change with each iteration.

![Calm record player beta visual](assets/calm-visuals.gif)

## Run

Install a current Rust toolchain, then:

```sh
cargo run --release
```

Run it directly in Kitty (not through a terminal multiplexer until graphics
passthrough has been configured).

To export the exact design canvas without opening the interactive UI:

```sh
cargo run -- --render-preview /tmp/waxyy-preview.png
```

Append the disc rotation in radians to inspect one of the 120 cached,
nearest-neighbor center-label frames. The photographed vinyl, reflections, and
tonearm remain exact source art:

```sh
cargo run -- --render-preview /tmp/waxyy-spin.png 2.4
```

## Controls

- `1`–`5`: select a mood
- `M`: cycle moods
- `Space`: play/pause
- `Left` / `Right`: discover the next unheard track
- `Up` / `Down`: volume
- `Q` / `Esc`: quit

## Jamendo configuration

Jamendo integration uses a client ID, not a checked-in credential. Put it in
your process environment when launching:

```sh
JAMENDO_CLIENT_ID=your_client_id cargo run --release
```

Never commit credentials or add them to this README.

Jamendo's client secret and public client ID are different values. Catalog
queries require the public ID from the Jamendo developer portal; the secret is
reserved for OAuth flows and is never sent to the public tracks endpoint.
