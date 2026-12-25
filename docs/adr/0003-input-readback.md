# 0003 · Display input readback

**Accepted.** Some Windows DDC routes report an input selector repeated in both bytes. Rejecting every wide value blocks useful routes. Masking high bits unconditionally could reinterpret a vendor status word as a destination.

PresSense treats input selector 0x60 as a special case. It accepts a repeated byte for 0F, 11, 12 or 1B only after a second identical raw read on the same handle and explicit advertisement. Preserve raw evidence for diagnosis. A cycle still rechecks current membership and order. Revalidate the route before one canonical write. Report a missing or mismatched post-write read as unconfirmed.

This costs another read on affected devices. Different encodings stay unsupported until independently characterized. Physical socket mapping still requires verification. See [research](../research.md) and [monitor setup](../monitor-inputs.md).
