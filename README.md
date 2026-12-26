<p align="center">
  <img src="app/resources/net.dunevent.Barkeep.svg" width="128" alt="Barkeep icon">
</p>

# Barkeep

Barkeep, the ***bar***code ***keep***er, is an adaptive loyalty card wallet for mobile Linux.

Your cards stay on your device. Barkeep has no accounts, no tracking, and no network connections of its own.

## Screenshots

<p align="center">
  <img src="docs/screenshots/cards.png" width="250" alt="The card grid, with starred cards first, tabs for groups, and group icons on each card">
  <img src="docs/screenshots/barcode.png" width="250" alt="A barcode shown full-screen in the card's color">
  <img src="docs/screenshots/qr.png" width="250" alt="A QR code shown full-screen in dark mode">
  <img src="docs/screenshots/select.png" width="250" alt="Several cards selected, with actions to star, archive, group, or delete them">
  <img src="docs/screenshots/groups.png" width="250" alt="Choosing an icon for a group">
  <img src="docs/screenshots/edit.png" width="250" alt="Editing a card, with a live preview of its barcode">
</p>

## Features

### Ready to scan

- Each card opens full-screen in its own color, with the code as large as it will fit
- 13 kinds of code, from everyday store barcodes and QR codes to PDF417, Aztec, and Data Matrix
- Star the cards you use most to keep them at the top
- Copy a card's number or its barcode image to send to someone else

### Quick to fill

- Scan a card with the camera, pick a photo or screenshot of it, or type it in and watch the barcode take shape as you go
- Bring your cards with you from Catima, Loyalty Card Keychain, UBcards, FidMe, Voucher Vault, or an Apple Wallet pass (`.pkpass`)
- Import a file from somewhere else, and Barkeep will find what cards it can and ask before adding them
- Cards you already have are recognized, so importing twice doesn't leave you with duplicates

### Easy to keep tidy

- Sort cards into groups, with a tab for each, and put a card in as many as you like
- Give each group an icon, shown on its cards, and choose whether the tabs show names, icons, or both
- Search by name, notes, or group
- Add notes and a link to any card
- Set the dates a card is valid, and have it archived or deleted once it expires
- Select several cards to star, archive, group, or delete them together
- Export everything to one file for a backup or a new phone, and import that same file into Catima if you ever want to switch

## Install

| <a href="https://ajdunevent.github.io/AJHub/"><picture><source media="(prefers-color-scheme: dark)" srcset="https://ajdunevent.github.io/AJHub/badges/button-dark.svg"><img src="https://ajdunevent.github.io/AJHub/badges/button-light.svg" alt="AJHub, published with FrogPak" height="48"></picture></a> | <a href="https://furihub.github.io/repo/"><picture><source media="(prefers-color-scheme: dark)" srcset="https://furihub.github.io/repo/badges/button-dark.svg"><img src="https://furihub.github.io/repo/badges/button-light.svg" alt="FuriHub, published with FrogPak" height="48"></picture></a> |
| --- | --- |
| x86_64 & aarch64 | aarch64 only |

## Data

Cards are saved in `$XDG_DATA_HOME/barkeep/cards.json` and interface state in `$XDG_STATE_HOME/barkeep/ui-state.json`.

## Feedback and support

Bugs and ideas are welcome in the [issue tracker](https://dev.dunevent.net/aj/Barkeep/issues). If you would like to support the work, [donations](https://dunevent.net/donate) are appreciated.

## AI Disclaimer

This project has relied extensively on AI-assisted development, primarily Anthropic's Claude (various models), under human direction and manual testing.

## License

GPL-3.0-or-later. See [LICENSE](LICENSE). The interface and group icons come from GNOME's [Icon Development Kit](https://gitlab.gnome.org/Teams/Design/icon-development-kit) (CC0), the set behind [Icon Library](https://gitlab.gnome.org/World/design/icon-library).
