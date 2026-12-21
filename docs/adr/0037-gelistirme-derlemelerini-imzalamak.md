# ADR-0037: macOS'ta geliştirme derlemeleri imzalanır

- **Durum:** Kabul edildi
- **Tarih:** 2026-12-21
- **Karar verenler:** Kamil

## Bağlam

Uygulama her açılışta ve her yeniden derlemede keychain için defalarca parola soruyordu. Sebep: macOS, bir
keychain öğesine verilen "Her Zaman İzin Ver" cevabını programın **imzasına** bağlar. `tauri dev` programı
`cargo run` ile, imzasız (ad-hoc) başlatır; her derleme macOS için başka bir programdır ve izin düşer. ADR-0034'ten
sonra öğe sayısı da arttı (şifre, izin mührü, mühür anahtarı), her biri ayrı bir istem.

Numara notu: ADR-0036, `claude/ask-panel-158c80` dalında (Ask panelinde Claude Code) kullanıldı.

## Karar

- `src-tauri/.cargo/config.toml` macOS hedefleri için bir cargo **runner** tanımlar: `scripts/sign-and-run.sh`
  derlenen programı çalıştırmadan önce `codesign` ile imzalar. `cargo run`, `tauri dev` ve `cargo test` bundan geçer.
- Kimlik depoda **durmaz**: `QUARRY_SIGN_IDENTITY` ortam değişkeninden okunur (ör. `Apple Development: Ad (ID)`).
  Değişken yoksa script hiçbir şey imzalamaz; başka makinelerde ve CI'da davranış değişmez.
- İmza kimliği (identifier) sabittir: `io.github.kamilyrb.<program adı>`, cargo'nun test programlarına eklediği
  hash atılır. Ana program için bu, Tauri identifier'ı ile aynıdır (`io.github.kamilyrb.quarry`).
- İmzalama başarısız olursa program yine çalışır, uyarı yazılır (geliştirmeyi durdurmaz; güvenlik katmanı değil).

## Değerlendirilen alternatifler

- **Kendi oluşturulan (self-signed) sertifika:** ücretsiz, ama elle güven ayarı ister; Kamil'in Apple geliştirici
  hesabı var.
- **Yalnızca paketlenmiş uygulamayı imzalamak (`tauri build`):** geliştirme sırasında sorular sürer.
- **Keychain öğelerini tek öğede birleştirmek:** istem sayısını azaltır ama ADR-0034'ün güvenlik tasarımına dokunur
  ve yeniden derlemede iznin düşmesini çözmez.
- **`tauri.conf.json` içine imza kimliği yazmak:** kişiye özel bilgi depoya girer.

## Sonuçlar

- Olumlu: "Her Zaman İzin Ver" yeniden derlemelerde geçerli kalır; depoya kişisel kimlik girmez.
- Olumsuz / kabul edilen riskler:
  - İmzalamaya ilk geçişte macOS mevcut öğeler için bir kez daha sorar (öğeler eski, imzasız programa kayıtlı).
  - Her çalıştırmada bir `codesign` çağrısı (yaklaşık 0,1 sn); test programları da imzalanır.
  - Apple Development sertifikası 1 yıl geçerlidir; yenilenince macOS yeniden sorar.
  - Makinede Apple'ın güncel ara sertifikası (WWDR G3) yoksa kimlik "geçerli" sayılmaz; elle kurulur.
- Takip edilmesi gerekenler: paketlenmiş uygulamanın (`tauri build`) ve `quarry-mcp`'nin Developer ID ile
  imzalanması ve notarization (dağıtım kararıyla birlikte); gerçek uygulamada istemlerin azaldığının denenmesi.
