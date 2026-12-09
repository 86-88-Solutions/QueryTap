# QueryTap brand assets

The QueryTap mark is **Pulse**: a magnifier whose lens holds a timing trace. It stands for looking into queries and timing them.

<p>
  <img src="png/app-icon-256.png" width="96" alt="QueryTap app icon">
  &nbsp;
  <img src="png/mark-512.png" width="96" alt="QueryTap mark">
</p>

## Files

| Path | Use |
| --- | --- |
| `svg/mark.svg` | Full-colour mark for light backgrounds |
| `svg/mark-dark.svg` | Full-colour mark for dark backgrounds |
| `svg/mark-mono.svg` | One-colour mark, uses `currentColor` |
| `svg/app-icon.svg` | App icon source, 48 px and up |
| `svg/app-icon-small.svg` | App icon source for 32 px and below, with a simpler trace and thicker lines |
| `svg/app-icon-macos.svg` | macOS app icon source: 824 px tile inside a 1024 px canvas |
| `svg/tray.svg` | One-colour tray glyph source |
| `png/app-icon-*.png` | App icon from 16 to 1024 px |
| `png/mark-512.png`, `png/mark-dark-512.png` | Mark as PNG |
| `icons/app.ico` | Windows app icon, 16 to 256 px |
| `icons/app.icns` | macOS app icon |
| `tray/macos/trayTemplate.png`, `trayTemplate@2x.png` | macOS menu bar template image, black and alpha only, 16 and 32 px |
| `tray/windows/tray-light.ico` | Windows tray icon, white glyph for a dark taskbar, 16 to 32 px |
| `tray/windows/tray-dark.ico` | Windows tray icon, dark glyph for a light taskbar, 16 to 32 px |
| `tray/linux/querytap-tray-22.png`, `-24.png` and `@2x` | Linux AppIndicator icons, light glyph |
| `tray/linux/querytap-tray-symbolic.svg` | Linux symbolic icon, recoloured by the desktop theme |
| `readme-header-light.png`, `readme-header-dark.png` | README banner |

## Colours

| Name | Light | Dark | Use |
| --- | --- | --- | --- |
| Panel / page | `#cfc9bb` | `#0e1a12` | Background |
| Surface | `#e2dccf` | `#132519` | Boxes, notes |
| Ink / text | `#1c1c18` | `#d6efd6` | Text, rules, mark ring |
| Muted text | `#3d3a33` | `#8fb293` | Secondary text |
| Link | `#1d5a28` | `#8be28b` | Links |
| Mark trace | `#2f7d3a` | `#8be28b` | The trace inside the mark |
| Screen | `#0e1a12` | `#0e1a12` | App window and code on the site, app icon tile |
| Phosphor | `#8be28b` | `#8be28b` | Text and lines on the screen |
| Amber | `#f0c24b` | `#f0c24b` | Only for a flagged or slow query |

All text pairs pass WCAG AA (4.5:1). The mark trace `#2f7d3a` is for the graphic only, not for text.

## Type

- **IBM Plex Sans Condensed**, bold, for headings and the wordmark. The wordmark is set in capitals with wide letter spacing: QUERYTAP.
- **IBM Plex Sans** for body text.
- **IBM Plex Mono** for code, SQL and small labels.

All three are free under the SIL Open Font License.

## Rules

- Keep clear space of a quarter of the mark's height on every side.
- Minimum size is 16 px. At 32 px and below use the small app icon or the tray glyph.
- Tray icons are one colour. Show state with a 6 px dot in the bottom right corner: green when capturing, amber when there is an issue.
- Do not stretch, outline, add shadows or gradients to the mark, or pair it with database logos.
