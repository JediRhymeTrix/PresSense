# PresSense mark

Use the [radar sweep SVG](media/pressense-mark.svg) on private documentation or a future site. Use a dark badge behind the mint app mark. The Windows and macOS tray use the same open sweep silhouette without the badge. Green indicates active monitoring and amber indicates paused or stopped. The center is transparent unless the user has enabled camera checks, when a separate red dot appears. The OS indicates actual camera capture.

Use the dark badge for larger launcher artwork and avoid stretching the sweep. Check Windows tray rendering at native size and at increased scaling. Live refresh may replace the mark only when the panel measurement is verified. Keep the status color and independent camera dot in that case.

The Windows launcher resource is generated from the shared rasterizer at build time. macOS packaging builds its signed bundle icon from the private PNG asset. PresSense uses portable packages. A future installer should use the same artwork.
