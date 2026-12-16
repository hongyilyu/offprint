# offprint logo

The word *offprint* in Old Standard Italic. The letters *off* carry a second impression in salmon ink that missed its mark.

## Files

| File | Use |
| --- | --- |
| `offprint-logo.svg` | Wordmark, display cut. Use at about 40px tall and above. |
| `offprint-logo-small.svg` | Wordmark, small cut with thicker strokes. Use below about 40px tall. |
| `*-dark.svg` | The same cut with paper-coloured letters, for dark backgrounds. |
| `*-mono.svg` | The same cut in one ink. The letters take `currentColor`, so inline the SVG. Loaded as an image it renders black. |
| `offprint-icon.svg` | App icon. Use at 64px and above. |
| `offprint-icon-48.svg`, `-32.svg`, `-16.svg` | Icon cuts for those pixel sizes. The 16px cut reduces the mark to two f's. |
| `public/favicon.ico` | The 16, 32 and 48px icon cuts in one file. |
| `public/apple-touch-icon.png` | The app icon at 180px with square corners, for home screens and apps that round the corners themselves. |

## Colours

| Name | Value |
| --- | --- |
| Ink | `#141414` |
| Salmon | `#EE8778` |
| Paper | `#F4F1EC` |

Salmon on white has a contrast ratio of 2.5:1, which is too low for text. Use salmon for fills and marks, with ink on top.

## Type

The letters are Old Standard TT Italic (SIL Open Font License 1.1), converted to outlines, so the files need no font installed. The small cuts thicken the letters with an SVG stroke on those outlines.
