use axum::body::Bytes;
use ring::digest::{SHA256, digest};
use std::{
    collections::HashMap,
    io::Cursor,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    fs,
    io::AsyncWriteExt,
    sync::{Mutex, RwLock},
};

const MAX_BYTES: usize = 256 * 1024;
const MAX_DIMENSION: u32 = 512;
const DECODE_LIMIT: usize = 4 * 1024 * 1024;

type Icon = (&'static str, Bytes);

macro_rules! bundled_icons {
    ($($name:literal),+ $(,)?) => {
        const BUNDLED: &[(&str, &[u8])] = &[
            $(($name, include_bytes!(concat!("../icons/", $name, ".svg")))),+
        ];
    };
}

bundled_icons!(
    "algorand",
    "aptos",
    "arbitrum",
    "arc",
    "avalanchec",
    "axelar",
    "base",
    "berachain",
    "bitcoin",
    "bitcoinblake2b",
    "bitcoincash",
    "bittensor",
    "cardano",
    "cbbtc",
    "celestia",
    "celo",
    "cosmos",
    "dai",
    "dash",
    "doge",
    "ethereum",
    "eurc",
    "gnosis",
    "hypercore",
    "hyperliquid",
    "injective",
    "ink",
    "internetcomputer",
    "kaspa",
    "kusama",
    "linea",
    "litecoin",
    "manta",
    "mantle",
    "monad",
    "monero",
    "near",
    "opbnb",
    "optimism",
    "osmosis",
    "plasma",
    "polkadot",
    "polygon",
    "pyusd",
    "robinhood",
    "seievm",
    "smartchain",
    "solana",
    "sonic",
    "stable",
    "starknet",
    "stellar",
    "sui",
    "tempo",
    "thorchain",
    "ton",
    "tron",
    "unichain",
    "usdc",
    "usde",
    "usdt",
    "wbtc",
    "xlayer",
    "xrp",
    "zcash",
    "zksync",
);

fn bundled_svg(key: &str) -> Option<&'static [u8]> {
    BUNDLED
        .iter()
        .find(|(name, _)| *name == key)
        .map(|(_, data)| *data)
}

pub fn bundled_icon(key: &str) -> Option<String> {
    bundled_svg(key).map(|_| format!("/icons/{key}.svg"))
}

fn token_key(url: &str) -> String {
    hex::encode(digest(&SHA256, url.as_bytes()))
}

pub fn token_icon(url: &str) -> String {
    format!("/icons/{}", token_key(url))
}

struct Token {
    url: String,
    retry_after: Mutex<Option<Instant>>,
}

pub(super) struct Icons {
    directory: PathBuf,
    client: reqwest::Client,
    tokens: RwLock<HashMap<String, Arc<Token>>>,
}

impl Icons {
    pub fn new(directory: PathBuf) -> Result<Self, reqwest::Error> {
        let client = reqwest::Client::builder()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(6))
            .build()?;
        Ok(Self {
            directory,
            client,
            tokens: RwLock::default(),
        })
    }

    pub async fn allow(&self, urls: impl Iterator<Item = String>) {
        let mut tokens = self.tokens.write().await;
        *tokens = urls
            .filter(|url| url.starts_with("https://assets.gemwallet.com/blockchains/"))
            .map(|url| {
                let key = token_key(&url);
                let token = tokens.remove(&key).unwrap_or_else(|| {
                    Arc::new(Token {
                        url,
                        retry_after: Mutex::default(),
                    })
                });
                (key, token)
            })
            .collect();
    }

    pub async fn get(&self, key: &str) -> Option<Icon> {
        if let Some(name) = key.strip_suffix(".svg") {
            return bundled_svg(name).map(|svg| ("image/svg+xml", Bytes::from_static(svg)));
        }
        let token = self.tokens.read().await.get(key).cloned()?;
        let mut retry_after = token.retry_after.lock().await;
        if retry_after.is_some_and(|when| when > Instant::now()) {
            return None;
        }
        for extension in ["png", "webp", "jpeg"] {
            if let Some(icon) = cached(&self.directory.join(format!("{key}.{extension}"))).await {
                return Some(icon);
            }
        }
        let Some((mime, bytes)) = self.download(&token.url).await else {
            *retry_after = Some(Instant::now() + Duration::from_secs(60));
            return None;
        };
        let extension = mime.strip_prefix("image/")?;
        let path = self.directory.join(format!("{key}.{extension}"));
        if self.save(&path, &bytes).await.is_err() {
            eprintln!("Could not cache token icon on disk");
        }
        Some((mime, bytes))
    }

    async fn save(&self, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
        fs::create_dir_all(&self.directory).await?;
        let tmp = path.with_extension(format!("{}.part", std::process::id()));
        let mut file = fs::File::create_new(&tmp).await?;
        let result = async {
            file.write_all(bytes).await?;
            file.flush().await?;
            drop(file);
            fs::rename(&tmp, path).await
        }
        .await;
        if result.is_err() {
            let _ = fs::remove_file(tmp).await;
        }
        result
    }

    async fn download(&self, url: &str) -> Option<Icon> {
        let mut response = self.client.get(url).send().await.ok()?;
        if !response.status().is_success()
            || response
                .content_length()
                .is_some_and(|n| n > MAX_BYTES as u64)
        {
            return None;
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.ok()? {
            if bytes.len() + chunk.len() > MAX_BYTES {
                return None;
            }
            bytes.extend_from_slice(&chunk);
        }
        token_image(bytes)
    }
}

async fn cached(path: &Path) -> Option<Icon> {
    let meta = fs::symlink_metadata(path).await.ok()?;
    if !meta.is_file() || meta.len() > MAX_BYTES as u64 {
        return None;
    }
    let bytes = fs::read(path).await.ok()?;
    token_image(bytes)
}

fn token_image(bytes: Vec<u8>) -> Option<Icon> {
    if bytes.len() > MAX_BYTES {
        return None;
    }
    let mime = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") && valid_png(&bytes) {
        "image/png"
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        use zune_jpeg::{
            JpegDecoder,
            zune_core::{bytestream::ZCursor, options::DecoderOptions},
        };
        let options = DecoderOptions::default()
            .set_max_width(MAX_DIMENSION as usize)
            .set_max_height(MAX_DIMENSION as usize)
            .set_strict_mode(true);
        JpegDecoder::new_with_options(ZCursor::new(&bytes), options)
            .decode()
            .ok()?;
        "image/jpeg"
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        let mut decoder = image_webp::WebPDecoder::new(Cursor::new(&bytes)).ok()?;
        decoder.set_memory_limit(DECODE_LIMIT);
        let (width, height) = decoder.dimensions();
        if width > MAX_DIMENSION || height > MAX_DIMENSION || decoder.is_animated() {
            return None;
        }
        decoder
            .read_image(&mut vec![0; decoder.output_buffer_size()?])
            .ok()?;
        "image/webp"
    } else {
        return None;
    };
    Some((mime, Bytes::from(bytes)))
}

fn valid_png(bytes: &[u8]) -> bool {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_limits(png::Limits {
        bytes: DECODE_LIMIT,
    });
    decoder.set_ignore_text_chunk(true);
    decoder.set_ignore_iccp_chunk(true);
    let Ok(mut reader) = decoder.read_info() else {
        return false;
    };
    let info = reader.info();
    if info.width > MAX_DIMENSION || info.height > MAX_DIMENSION || info.animation_control.is_some()
    {
        return false;
    }
    let Some(size) = reader.output_buffer_size() else {
        return false;
    };
    reader.next_frame(&mut vec![0; size]).is_ok() && reader.finish().is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn browser_icons_are_local_vectors_and_distinguish_bitcoin_forks() {
        let icons = Icons::new(PathBuf::new()).unwrap();
        for (name, _) in BUNDLED {
            let path = bundled_icon(name).unwrap();
            let (mime, bytes) = icons
                .get(path.strip_prefix("/icons/").unwrap())
                .await
                .unwrap();
            assert_eq!(mime, "image/svg+xml");
            let svg = std::str::from_utf8(&bytes).unwrap();
            assert!(
                svg.starts_with("<svg ")
                    && svg.contains("viewBox=")
                    && svg.trim_end().ends_with("</svg>"),
                "{name}"
            );
            for tag in ["<image", "<script", "<foreignObject", "href=", "data:"] {
                assert!(!svg.contains(tag), "{name}: {tag}");
            }
            assert!(token_image(bytes.to_vec()).is_none());
        }
        assert_ne!(bundled_svg("bitcoin"), bundled_svg("bitcoinblake2b"));
        assert!(icons.get("unknown.svg").await.is_none());
        assert!(icons.get("bitcoin").await.is_none());
    }

    #[test]
    fn token_icons_detect_format_and_reject_bad_images() {
        let jpeg = include_bytes!("../tests/fixtures/blue.jpg");
        assert_eq!(
            token_image(jpeg.to_vec()),
            Some(("image/jpeg", Bytes::from_static(jpeg)))
        );
        assert!(token_image(jpeg[..32].to_vec()).is_none());
        let webp = |width: u32| {
            let mut bytes = Vec::new();
            image_webp::WebPEncoder::new(&mut bytes)
                .encode(
                    &vec![0; width as usize * 3],
                    width,
                    1,
                    image_webp::ColorType::Rgb8,
                )
                .unwrap();
            bytes
        };
        let bytes = webp(1);
        assert_eq!(
            token_image(bytes.clone()),
            Some(("image/webp", Bytes::from(bytes)))
        );
        assert!(token_image(webp(MAX_DIMENSION + 1)).is_none());
        assert!(token_image(b"RIFFxxxxWEBP".to_vec()).is_none());
        assert!(token_image(vec![0xff, 0xd8, 0xff, 0xd9]).is_none());
        assert!(token_image(b"<html>Not found</html>".to_vec()).is_none());
    }

    #[tokio::test]
    async fn browser_icon_cache_requires_the_active_token() {
        let directory = std::env::temp_dir().join(format!("gw-icons-{}", std::process::id()));
        fs::create_dir(&directory).await.unwrap();
        let icons = Icons::new(directory.clone()).unwrap();
        let url = "https://assets.gemwallet.com/blockchains/solana/assets/example/logo.png";
        let other = "https://other.example/logo.png";
        let key = token_key(url);
        let mut bytes = Vec::new();
        png::Encoder::new(&mut bytes, 1, 1)
            .write_header()
            .unwrap()
            .write_image_data(&[0])
            .unwrap();
        assert!(!valid_png(&bytes[..32]));
        let path = directory.join(format!("{key}.png"));
        icons.save(&path, &bytes).await.unwrap();
        assert!(icons.get(&key).await.is_none());
        icons.allow([url.into(), other.into()].into_iter()).await;
        assert!(icons.get(&token_key(other)).await.is_none());
        assert!(icons.get("../state.json").await.is_none());
        assert_eq!(
            icons.get(&key).await,
            Some(("image/png", Bytes::from(bytes)))
        );
        icons.allow(std::iter::empty()).await;
        assert!(icons.get(&key).await.is_none());
        fs::write(&path, b"bad png").await.unwrap();
        assert!(cached(&path).await.is_none());
        fs::remove_file(path).await.unwrap();
        fs::remove_dir(directory).await.unwrap();
    }
}
