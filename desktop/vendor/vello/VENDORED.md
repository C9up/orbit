# vello 0.12.1, with one addition

From [crates.io](https://crates.io/crates/vello/0.12.1), Apache-2.0 OR MIT. The
only change: `src/room.rs`, and the few lines marked `orbit:` that let it in
(`src/lib.rs`, `src/render.rs`, `src/wgpu_engine.rs`). It lets the caller size
the buffers vello sizes for its largest test scenes, and reads back what each
frame needed. `desktop/src/room.rs` decides the sizes. And one line that compiles
the longest shaders first, for the start to be shorter.

To update: copy the new version's `src` and `Cargo.toml` over these, then put
`room.rs` and the marked lines back. Check that `PTCL_PER_TILE` and the counters
in `BumpAllocators` still match its shaders. `cargo test room` draws the same
picture with too little room and with plenty.

To drop: when vello sizes its buffers by itself, remove this folder and
`[patch.crates-io]`.
