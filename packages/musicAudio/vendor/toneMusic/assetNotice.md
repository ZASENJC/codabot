# Vorbis setup profile

`vorbis-mono-setup.bin` derives from the pinned stereo setup in
`vendor/rusty_vorbis/src/setup_q4_stereo.bin`. The two mapping coupling
fields (original bit ranges 32933..32944 and 32987..32998, LSB first)
are replaced with a zero coupling flag. Codebooks, floors, residue-2
tables and block sizes remain identical, except the residue end fields at
original bit positions 32458 and 32704 are halved (224 to 112, 1760 to 880)
to address one interleaved channel instead of two. This lets the existing residue-2
encoder encode a real mono stream without duplicating channels.

The profile is configuration data, validated by both Symphonia and FFmpeg.
No native encoder or FFI is shipped or called at runtime.
