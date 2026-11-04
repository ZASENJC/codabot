# WASM integration patch

Upstream: crates.io `rusty_vorbis` 0.1.1, unmodified license retained in LICENSE.
The upstream Git revision is recorded in the source distribution's .cargo_vcs_info.json; that metadata file is not included in this copy.

The upstream encoder always spawns scoped threads, including when parallelism is one.
On wasm32-unknown-unknown this panics because host threads are unavailable.
The source distribution patches `produce_all` in src/lib.rs: wasm32 executes the same
block encoder serially; native targets retain the scoped-thread implementation.
This copy also removes test-only Rust code. Runtime codec algorithms, tables, output
packing and license text are unchanged by that removal.
