# How Kepler looks

**Character:** a calm desk. The work stands out, the interface does not.
**Measure:** claude.ai for calm, Antigravity for the density of the agent views.
**Who uses it and where:** one person who follows many agents, for hours, often with the window at half of the screen, and from a phone.

The values live in `:root` of `desktop/src/renderer/src/command-center/commandCenter.css`. No other size is written by hand.

## Text

| Token | Size | Use |
|---|---|---|
| `--cc-fs-xs` | 12 px | notes, counters, times |
| `--cc-fs-sm` | 13 px | the interface: rows, buttons, tabs |
| `--cc-fs-md` | 14 px | names of things, text of a card |
| `--cc-fs-base` | 15 px, 16 px for a finger | what a person reads or writes at length |
| `--cc-fs-lg` | 18 px | title of a part, empty states |
| `--cc-fs-xl` | 24 px | title of the page |

They are in `rem`: a person who asks for larger text gets it.

## Corners

| Token | Size | Use |
|---|---|---|
| `--cc-radius-sm` | 6 px | small controls, what sits inside a control |
| `--cc-radius-md` | 10 px | buttons, fields, rows |
| `--cc-radius-lg` | 16 px | cards, panels, menus, the composer |

A dot and a pill are round.

## Space

Steps of 4 px. 1 and 2 px only for lines and optical corrections. The title of every page starts on the same line, 52 px tall like the tabs beside it.

## Things to press

32 px at least with a mouse, 44 px with a finger. One rule in `commandCenter.css` gives them to every control.

## Colour

Two themes, Catppuccin Mocha and Latte. The accent means "chosen" or "the one thing to do here". Red waits for a person, yellow works, green is done.

## Motion

120 ms for a control, 180 ms for a menu, 260 ms for a panel. None for who asks for less motion.

## Ask first

Colours, typefaces, and where the pages and the sidebar are.

## Exceptions

- deroga spazi 4.5,10.5: the drawn faces of the agents carry a margin in proportion to their size, set by the library that draws them
