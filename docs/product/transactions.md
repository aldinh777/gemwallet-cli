# Transaction status and recovery

[Product guide](../PRODUCT.md) · [CLI guide](../CLI.md) · [Networks](../CHAINS.md)

Use `Ctrl+F` to search locally saved transactions. The results depend on the records in this data directory. A wallet restored from a phrase may have activity that is missing from local search.

| What happened                                                               | What to do                                                                                                                                                  |
| --------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------- |
| A known transaction is pending                                              | Keep its wallet active for status checks. After a restart, reopen the same wallet and data directory.                                                       |
| A standard transfer or swap may have been broadcast without a returned hash | Press `U` in the wallet overview. Check the sender’s activity independently. Esc leaves the warning in place.                                               |
| You have verified the outcome                                               | Typing `CHECKED` clears the warning and permits another submission. It cannot cancel a payment.                                                             |
| A Monero send is unresolved                                                 | Follow the [Monero scan and retry flow](../CLI.md#scan-receive-and-send). Resending the saved signed transaction is different from preparing a new payment. |

A balance increase alone cannot identify the sender or prove a particular transaction settled. See [submission checks](transfer.md#cli-submission-and-recovery) and [swap destinations](swap.md).
