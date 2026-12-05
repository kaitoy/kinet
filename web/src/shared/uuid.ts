let lastTimestampMs = 0;
let lastCounter = 0;

function formatUuid(bytes: Uint8Array): string {
  const hex = Array.from(bytes, (b) => b.toString(16).padStart(2, '0')).join('');
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20, 32)}`;
}

/**
 * Generates a strictly monotonic RFC 9562 UUIDv7 identifier using Web Crypto randomness.
 * Within the same millisecond, a 12-bit sub-millisecond counter in `rand_a` preserves ordering.
 */
export function generateUuidV7(): string {
  const bytes = new Uint8Array(16);
  crypto.getRandomValues(bytes);

  const now = Date.now();
  if (now > lastTimestampMs) {
    lastTimestampMs = now;
    // Keep top bit of the 12-bit counter clear so at least 2,048 same-ms increments fit before rollover.
    lastCounter = ((bytes[6] & 0x07) << 8) | bytes[7];
  } else {
    lastCounter += 1;
    if (lastCounter > 0x0fff) {
      lastTimestampMs += 1;
      lastCounter = ((bytes[6] & 0x07) << 8) | bytes[7];
    }
  }

  let ts = lastTimestampMs;
  for (let i = 5; i >= 0; i--) {
    bytes[i] = ts & 0xff;
    ts = Math.floor(ts / 256);
  }

  bytes[6] = 0x70 | ((lastCounter >>> 8) & 0x0f);
  bytes[7] = lastCounter & 0xff;
  bytes[8] = (bytes[8] & 0x3f) | 0x80;

  return formatUuid(bytes);
}
