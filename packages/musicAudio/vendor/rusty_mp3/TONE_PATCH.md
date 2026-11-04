# Local codec correction

Based on rusty_mp3 1.0.1 from crates.io; the original source and Apache-2.0
license are retained. The per-granule quantizer budget is capped at 4095
bits, the largest representable `part2_3_length` (12 bits). Without this cap,
high-bitrate MPEG-2/2.5 mono frames can wrap the serialized length and lose
audio data despite carrying a valid frame header. The portable matrix dispatcher
also marks its SIMD-only parameter as unused on WASM, without changing behavior. The same correction also
protects MPEG-1 mono at high rates.

Regression: `scripts/check-audio-codecs.mjs` independently decodes mono and
stereo CBR/VBR at all nine supported rates and verifies content, exact frame
count and alignment. No FFI, native encoder or runtime dependency was added.
