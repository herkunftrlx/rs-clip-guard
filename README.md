# rs-clip-guard

[![Rust](https://img.shields.io/badge/Dil-%25100_Saf_Rust_(2024)-orange?logo=rust)](https://www.rust-lang.org/)
[![Platform](https://img.shields.io/badge/Platform-Windows_10%2F11_x64-0078D6?logo=windows)](https://github.com/herkunftrlx/rs-clip-guard)
[![Dependencies](https://img.shields.io/badge/Bağımlılık-3_Crate_(windows%2C_regex%2C_zeroize)-blueviolet)](Cargo.toml)
[![License: MIT](https://img.shields.io/badge/Lisans-MIT-blue.svg)](LICENSE)

> **English overview:** RAM-only Windows clipboard guard and system tray utility written in pure Rust (`windows`, `regex`, `zeroize`). Detects copied API keys, tokens, private keys, high-entropy strings, and password-manager-excluded items (`ExcludeClipboardContentFromMonitorProcessing`), clears them after a configurable TTL only if the clipboard sequence number is unchanged, keeps the last 20 entries in `Zeroizing<String>` RAM-only history, and provides global hotkeys for history popup (`Ctrl+Alt+V`) and safe plain-text paste (`Ctrl+Alt+Shift+V`).

Yalnızca RAM üzerinde çalışan, diske tek bayt yazmayan, sırları algılayıp süresi dolunca panodan otomatik temizleyen taşınabilir Windows sistem tepsisi aracı (`clip-guard.exe`).

---

## Özellikler

- **Yalnızca RAM'de Geçmiş (`src/history.rs`):**
  - En fazla **20** kayıtlık halka bellek (`VecDeque`), ardışık aynı kopyalamaları tekilleştirir.
  - Her kayıt `zeroize::Zeroizing<String>` içinde tutulur; süre dolduğunda, kapasite aşıldığında veya çıkışta bellek sıfırlanır.
  - Önizlemeler Unicode karakter sınırına duyarlıdır (`≤ 60` karakter + `…`); sır kayıtları `•••• <kind> (<n>s)` biçiminde maskelenir.
- **Sır Algılama (`src/classify.rs`):**
  - GitHub (`ghp_/...`, `github_pat_`), Anthropic (`sk-ant-...`), OpenAI (`sk-...` / `sk-proj-...`), AWS (`AKIA...`), Google (`AIza...`), Slack (`xox[baprs]-...`), JWT ve PEM özel anahtar başlıkları.
  - **Yüksek entropili belirteçler:** boşluksuz, 20–256 karakter, Shannon entropisi `≥ 4.2` bit/karakter, `≥ 3` karakter sınıfı, `://` içermeyen ve sürücü harfi/`/` ile başlamayan dizgeler.
  - Parola yöneticilerinin işaretlediği `ExcludeClipboardContentFromMonitorProcessing` pano biçimi.
- **Güvenli Otomatik Temizleme (`src/clipboard.rs`):**
  - `GetClipboardSequenceNumber()` kilidi sayesinde pano yalnızca süre dolduğunda **hâlâ aynı sırrı taşıyorsa** temizlenir; araya başka bir kopyalama yaptıysanız üzerine yazmaz.
- **Küresel Kısayollar ve Sistem Tepsisi (`src/tray.rs`, `src/main.rs`):**
  - **`Ctrl+Alt+V`**: Son 10 pano önizlemesini açan açılır menü (`TrackPopupMenu`).
  - **`Ctrl+Alt+Shift+V`**: Pano metnini satır sonu tutarlı ve sondaki boşluk/yeni satırlar kırpılmış düz metin olarak (`CF_UNICODETEXT`) panoya koyup `Ctrl+V` gönderir (komutların otomatik çalışmasını önler).
  - Tepsi menüsü: `Geçmiş`, `Duraklat` / `Devam Et`, `Çıkış`.

---

## Kullanım

| Argüman | Açıklama |
| :--- | :--- |
| `clip-guard.exe` | Varsayılan `30` saniye otomatik temizleme süresiyle sistem tepsisinde başlar |
| `clip-guard.exe --expire-secs <1..=3600>` | Sır otomatik temizleme süresini saniye cinsinden ayarlar |

---

## Mimari Özeti

```text
Win32 Gizli Pencere + Tepsi (src/main.rs, src/tray.rs)
  ├── AddClipboardFormatListener (WM_CLIPBOARDUPDATE)
  ├── RegisterHotKey (Ctrl+Alt+V, Ctrl+Alt+Shift+V)
  └── Pano RAII Sarmalayıcı (src/clipboard.rs)
           │
   ├── classify.rs   (token regex + Shannon entropi)
   ├── history.rs    (Zeroizing<String>, cap=20, expire/preview)
   └── normalize.rs  (CRLF tutarlı, trailing newline kırpma)
```

---

## Bilinen Sınırlamalar

- `windows_subsystem = "windows"` ile derlendiği için konsol çıktısı üretmez; geçersiz argümanlarda çıkış koduyla kapanır.
- Kısayollar (`Ctrl+Alt+V` / `Ctrl+Alt+Shift+V`) başka bir uygulama tarafından tutuluyorsa araç çalışmaya devam eder ancak ilgili kısayol devre dışı kalır.
- `Zeroizing<String>` uygulama içi bellek kopyalarını sıfırlar; işletim sistemi pano geçmişi (`Win+V`) veya üçüncü parti pano yöneticileri devreye girerse onlar kendi kopyalarını saklayabilir.
- Yalnızca `CF_UNICODETEXT` metin kayıtları geçmişte tutulur.

---

## Derleme ve Doğrulama

```powershell
cargo test --locked
cargo clippy --all-targets --locked -- -D warnings
cargo build --release --locked
```

---

## Lisans

Bu proje [MIT Lisansı](LICENSE) ile lisanslanmıştır.
