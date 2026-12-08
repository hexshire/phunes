# Themes

The look follows your system (light or dark) until you pick a theme in **settings → theme**: `light`,
`dark`, `classic` (a green terminal look) or one you import.

<table>
  <tr>
    <td width="50%">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="img/chat-light.png">
        <img src="img/chat-dark.png" alt="A room in the other look">
      </picture>
      <p align="center">Light and dark follow your system</p>
    </td>
    <td width="50%">
      <img src="img/theme-classic.png" alt="The classic theme: green on black, pixel font">
      <p align="center">The <code>classic</code> theme</p>
    </td>
  </tr>
</table>

A theme is a small JSON file. **settings → theme → `import`** takes a file or pasted text, `export` and
`copy` give the JSON of the theme you see, `delete` removes an imported one. Imported themes travel in the
encrypted backup. The chosen theme is also kept unencrypted on the device (only its colours, font and
radius), so the password screen already shows it. The built-in themes use the same format
([`cliente/src/temas/`](../cliente/src/temas/)).

## Format

```json
{
  "name": "ocean",
  "colors": {
    "background": "#06212e",
    "surface": "#0b2f40",
    "raised": "#123b4f",
    "border": "#17465c",
    "border_strong": "#256078",
    "text": "#e6f6ff",
    "muted": "#9cc3d5",
    "faint": "#6a95a8",
    "accent": "#1fb6ff",
    "on_accent": "#04141c",
    "own": "#0e4a63",
    "own_text": "#e6f6ff",
    "own_label": "#7fd6ff",
    "other": "#0f3a4e",
    "other_text": "#e6f6ff",
    "other_label": "#5fe0c0",
    "link": "#7fd6ff",
    "selection": "#14506b",
    "warning": "#ffc157",
    "danger": "#ff6b6b",
    "success": "#4fd18b",
    "overlay": "#000000b3"
  },
  "font": "mono",
  "radius": 6
}
```

- `name`: 1 to 32 characters, not `system`, `light`, `dark` or `classic`.
- `colors`: all 22, no others, each `#rgb`, `#rrggbb` or `#rrggbbaa`:

  | Color | Where |
  | ----- | ----- |
  | `background` | behind everything (and behind the messages) |
  | `surface` | panels and dialogs |
  | `raised` | buttons, fields and hovered rows |
  | `border`, `border_strong` | lines and field edges |
  | `text`, `muted`, `faint` | text, labels, and times and hints |
  | `accent`, `on_accent` | primary buttons, focus, the logo, and the text on them |
  | `own`, `own_text`, `own_label` | your message bubbles |
  | `other`, `other_text`, `other_label` | everyone else's |
  | `link` | clickable text |
  | `selection` | the selected room |
  | `warning`, `danger`, `success` | status colours |
  | `overlay` | behind dialogs and the image viewer |

- `font`: `system` and `mono` (the two fonts that come with egui: Ubuntu Light and Hack) or `pixel`
  (Departure Mono, bundled; it also brings back the old `░▒▓` ornaments). No fonts from elsewhere.
- `radius`: corner rounding, 0 to 16 px.
- Up to 8 kB. Anything else (an unknown key, a missing one, a colour in another form) is rejected and
  nothing changes.
