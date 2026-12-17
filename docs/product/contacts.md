# Contacts

[Product guide](../PRODUCT.md) · [CLI guide](../CLI.md) · [Networks](../CHAINS.md)

In the CLI, press `P` to open Contacts and view saved addresses. Press `n` to create a contact, `a` to add an address to the selected contact, `Enter` to edit, or `d` to remove an address. Removing the last address removes its contact. The editor accepts pasted addresses and supported payment URIs. It saves the recipient and memo, leaving out any payment amount.

On Network, press Enter or `/` to search by network name or symbol. Use Up and Down to browse matches. Enter applies the selection and moves to Address. Escape cancels the search and keeps the draft. Left and Right cycle networks directly on the form.

In Send, `Ctrl+P` opens the recipient picker for the selected network and `Ctrl+S` saves the current recipient to Contacts. Review shows the contact name, full address, and memo or tag. Manually changing a recipient after picking a contact clears the auto-filled memo. Search for Monero or XMR to save a mainnet address. Monero sends offer saved contacts and other wallets with Monero enabled. The editor checks each address with the same validator used for transfers and hides the memo field.

Contacts are shared across wallets in the same data directory and included in [encrypted backups](../CLI.md#protect-and-restore-your-wallets). See [recipient input](../DEEPLINKS.md) and [Send](transfer.md#send).
