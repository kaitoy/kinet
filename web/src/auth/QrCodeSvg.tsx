import { useMemo } from 'react';
import { encode } from 'uqr';

/** Props for {@link QrCodeSvg}. */
export interface QrCodeSvgProps {
  /** Text payload encoded into the QR code (for example, an `otpauth://` URI). */
  value: string;
  /** Accessible name exposed via `aria-label` on the rendered SVG image. */
  label: string;
  /** Rendered width and height in CSS pixels (defaults to `192`). */
  size?: number;
}

/**
 * Pure-JavaScript SVG QR code renderer backed by `uqr` with zero WASM overhead.
 *
 * Always renders dark modules over a crisp white quiet-zone container so authenticator apps
 * can scan the code reliably in both light and dark themes.
 */
export function QrCodeSvg({ value, label, size = 192 }: QrCodeSvgProps) {
  const { matrixSize, path } = useMemo(() => {
    const encoded = encode(value, { border: 2 });
    let d = '';
    for (let y = 0; y < encoded.size; y += 1) {
      const row = encoded.data[y];
      for (let x = 0; x < encoded.size; x += 1) {
        if (row[x]) {
          d += `M${x} ${y}h1v1h-1z`;
        }
      }
    }
    return { matrixSize: encoded.size, path: d };
  }, [value]);

  return (
    <div className="inline-flex rounded-[var(--radius-md)] border border-border bg-white p-2 shadow-xs">
      <svg
        role="img"
        aria-label={label}
        width={size}
        height={size}
        viewBox={`0 0 ${matrixSize} ${matrixSize}`}
        shapeRendering="crispEdges"
        className="block"
      >
        <rect width={matrixSize} height={matrixSize} fill="#ffffff" />
        <path d={path} fill="#000000" />
      </svg>
    </div>
  );
}
