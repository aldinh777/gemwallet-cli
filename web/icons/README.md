# Bundled SVG icons

The web server embeds the SVGs in [icons.rs](../src/icons.rs) at compile time. Native filenames use the [chain ID](../../docs/CHAINS.md). The [browser adapter](../../tui/src/app/browser.rs) matches tokens using Core’s chain and contract IDs. A ticker alone cannot identify a token.

Only reviewed local files are served as SVG. Keep them self-contained with a viewBox, vector shapes and local gradients or masks. Check each icon in both themes at mobile size and at high zoom. Other tokens use the server’s PNG, WebP and JPEG cache and fall back to colored initials.

## Artwork sources

| Artwork | Source |
| --- | --- |
| Most networks and the eight token icons | [Web3 Icons](https://github.com/0xa3k5/web3icons/tree/a894e5907b2ecb96802ccf743e439ac8806e7e86/raw-svgs), branded and background variants, [MIT](Web3Icons-LICENSE) |
| Bittensor | [Cryptofonts TAO](https://github.com/Cryptofonts/cryptoicons/blob/f7c78904c6dbad90722e53925f57bbca88419d3f/assets/tao.svg), [GPL v3](Cryptofonts-LICENSE) |
| Dogecoin | [Cryptocurrency Icons DOGE](https://github.com/spothq/cryptocurrency-icons/blob/master/svg/color/doge.svg), [CC0](Spothq-LICENSE) |
| Bitcoin BLAKE2b | Custom gold coin design for XBT, distinct from the orange BTC icon |
