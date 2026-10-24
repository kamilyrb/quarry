# Yol haritası

Mockup: `docs/design/mockup.html`. Zorluk: 🟢 kolay · 🟡 orta · 🔴 zor.

## Durum (2026-10-24)

**Bitti:** Tauri 2 + React iskeleti, Material 3 stilleri, i18n (en), mock/Tauri API katmanı, workspace modeli ve
JSON kalıcılığı (Rust), bağlantı grupları ile gezgin (Groups/Environment görünümü, ortam filtresi), danger zone
çerçeve/rozet/şerit, durum çubuğu.
- **SQL sınıflandırıcı** (`src-tauri/src/classifier.rs`, `pg_query`, ADR-0010).
- **PostgreSQL oturumu ve çalıştırıcı** (`src-tauri/src/db/`, ADR-0011): keychain'de şifre, read-only
  katmanları (BEGIN READ ONLY + SET LOCAL + ayar doğrulama + volatile fonksiyon kontrolü + portal limiti +
  advisory lock kontrolü), yetki uyarıları, uzak hostlarda zorunlu TLS, korumalı bağlantı değişiklikleri için
  onaylı komut. db-safety-reviewer'dan iki tur geçti; kalan bilinen boşluk: yalan volatility etiketli / view içindeki
  kullanıcı fonksiyonları (sadece salt-okuma DB rolü kapatır, ADR-0011).
  Tauri command'ları ve mock API hazır; SQL konsolu henüz yok.
- **Bağlantı / grup dialog'ları** (`src/features/connections/`, ADR-0012): yeni/düzenle, zorunlu ortam,
  prod önerisi, gerçek "Test connection" (`test_connection`), korumalı değişiklikte ad yazarak onay, bağlantı +
  şifre tek çağrıda (hedef değişince eski şifre silinir), benzersiz bağlantı adları. db-safety-reviewer'dan geçti.
  Bağlantı/grup silme henüz yok.
- **SQL konsolu** (`src/features/console/`, ADR-0013): sekmeler (ortam renkli), CodeMirror 6 editör (PostgreSQL
  sözdizimi, ⌘↵ imleçteki statement'ı ya da seçimi çalıştırır), TanStack Virtual ile sonuç grid'i, Messages paneli,
  iptal, sunucu hatası / read-only ihlali konumunun editörde işaretlenmesi, read-only'de okuma dışı statement'ı
  göndermeden engelleme, riskli statement'ta (WHERE'siz UPDATE/DELETE, DROP, TRUNCATE; staging'de her yazma) onay,
  yetki uyarıları şeridi. Native uygulamada gerçek PostgreSQL ile uçtan uca denendi.
- **Şema ağacı** (`src/features/explorer/SchemaTree.tsx`, `src-tauri/src/db/metadata.rs`, ADR-0014):
  şema → tablolar / view'lar / foreign / sequence / fonksiyonlar → kolonlar (PK/FK, tip, NULL'lanabilirlik), tahmini
  satır sayısı, çift tıkla `SELECT … LIMIT 100` konsolu. Katalog sorguları read-only oturumda READ ONLY transaction'da.
- **Sonuç grid'i iyileştirmeleri** (ADR-0015): sorgu başına satır limiti (100 / 1.000 / 10.000 / 100.000),
  kesilen okumalarda "daha yüksek limitle yeniden çalıştır" (yazmalarda yok), sabit ve sürüklenebilir kolon genişlikleri,
  hücre / satır seçimi, ⌘C ile kopyalama (satır TSV).
- **Write unlock** (ADR-0016): prod'da gerekçe + veritabanı adı + 5/10/30 dk ile yazma açma (backend
  durumu, süre dolunca kendiliğinden kapanır, "Lock now"), açıkken her yazma ad yazılarak onaylanır ve kendi
  `READ WRITE` transaction'ında çalışır, `BEGIN`/`COMMIT`/`SET` yine engelli, okumalar read-only kalır. Yerel JSONL
  audit log (`~/Library/Application Support/io.socradar.socviewer/audit.log`), fail closed.
- **Bağlantı / grup silme** (ADR-0017): prod / read-only bağlantı ad yazılarak silinir; oturum kapanır
  (unlock açıksa audit'e `lock`), keychain kaydı silinir, sekmeler kapanır. Sadece boş gruplar silinir.
- Testler: 80 Rust (34'ü gerçek PostgreSQL ister: `SOCVIEWER_TEST_PG=postgres://user:pw@localhost:port/db`,
  yoksa atlanır) + 39 frontend.

**Sıradaki (Faz 1 devamı), önerilen sıra:**
1. Audit log görüntüleyici; sorgu geçmişi (yerel).
2. Şema ağacında arama ve sanallaştırma; tablo yapısı / DDL görünümü (Faz 2).

Not: Native uygulama gerçek PostgreSQL ile uçtan uca denendi (2026-10-24): bağlantı, keychain, read-only transaction,
1000 satır sınırı, engellenen DELETE/SET, sunucu hatası. Tasarım sadeleştirme keşifleri
`docs/design/mockup-v2-compact.html` ve `mockup-v3-layout.html`'de; şimdilik mevcut tasarımla devam (Kamil).

## Faz 1: Çekirdek (MVP)

| Özellik | Zorluk | Not |
|---|---|---|
| Bağlantı yönetimi, keychain, ortam etiketi | 🟢 | `keyring` crate |
| Bağlantı grupları (iç içe), iki görünüm | 🟢 | ADR-0007 |
| Şema ağacı (schema/tablo/view/fonksiyon/sequence/kolon) | 🟢 | `information_schema` + `pg_catalog` |
| SQL editörü, sekmeler, syntax highlighting | 🟢 | Monaco veya CodeMirror 6 |
| Sorgu çalıştırma, iptal, sayfalı sonuç | 🟡 | `pg_cancel_backend`, streaming |
| Sanal (virtualized) sonuç grid'i | 🟡 | 1M satırda akıcı olmalı |
| **Read-only koruma ve prod danger zone** | 🟡 | ADR-0004. SQL sınıflandırıcı için kapsamlı testler |
| Açık/koyu tema, Material 3 token'ları | 🟢 | ADR-0005 |

## Faz 2: Günlük iş

| Özellik | Zorluk | Not |
|---|---|---|
| Grid'de düzenleme, bekleyen değişiklikler, SQL önizleme | 🟡 | PK yoksa düzenleme kapalı |
| Tablo yapısı ve DDL | 🟡 | `pg_get_*def` fonksiyonları; tam DDL üretimi detaylı iş |
| Sorgu geçmişi, kayıtlı ve parametreli sorgular | 🟢 | Lokal SQLite |
| Komut paleti (⌘K) | 🟢 | |
| Export: CSV, JSON, SQL INSERT, Markdown, XLSX | 🟢 | |
| SSH tüneli, SSL | 🟡 | `russh` |
| Audit log, write unlock, onay akışları | 🟢 | |
| Tahmini etkilenecek satır sayısı | 🟡 | EXPLAIN tahmini, kesin sayı değil. UI bunu "tahmin" olarak söylemeli |
| Kod imzalama ve dağıtım (macOS / Windows) | 🟡 | Apple Developer hesabı gerekir (şimdilik yok). İmzayla: keychain her dev derlemesinde sormaz, Touch ID'li keychain (Data Protection, `RequireUserPresence`) ve prod write unlock'ta Touch ID / Windows Hello mümkün olur |
| Uygulama adı değişikliği (gerekirse) | 🟢 | Görünen ad kolay; `identifier` (config klasörü) ve keychain servis adı değişirse tek seferlik taşıma gerekir |

## Faz 3: Akıllı özellikler

| Özellik | Zorluk | Not |
|---|---|---|
| Bağlama duyarlı autocomplete (alias, JOIN, CTE) | 🔴 | Yarım yazılmış SQL'i tolere eden bir parser gerekiyor |
| Görsel EXPLAIN ve index önerisi | 🟡 | `EXPLAIN (ANALYZE, FORMAT JSON)` |
| ER diyagramı (otomatik yerleşim) | 🟡 | `elkjs` |
| Ortamlar arası şema karşılaştırma | 🔴 | Diff + migration üretimi |

## Faz 4: Performans içgörüleri (sonra)

Hepsi okuma tabanlı, yani prod'da güvenle kullanılabilir.

| Özellik | Zorluk | Not |
|---|---|---|
| Aktif oturumlar, bekleme olayları, cancel/kill | 🟡 | `pg_stat_activity`. Kill, prod'da yazma gibi korunur |
| En yavaş / en sık sorgular | 🟡 | `pg_stat_statements` eklentisi kurulu olmalı |
| Kilitler ve bloklama zincirleri | 🟡 | `pg_locks` + `pg_blocking_pids()` |
| Kullanılmayan / kopya index'ler, bloat, vacuum durumu | 🟡 | `pg_stat_user_indexes`, `pg_stat_user_tables` |
| Plan karşılaştırma (çalıştırmalar / ortamlar arası) | 🔴 | |

## Faz 5: Veri görselleştirme ve dashboard'lar (sonra)

Metabase benzeri: sorgulardan grafik ve dashboard üretip uygulama içinde kullanmak.

| Özellik | Zorluk | Not |
|---|---|---|
| Sonuç setinden grafik (bar, line, area, pie, scatter, pivot) | 🟡 | Sonuç panelindeki "chart" butonu. ECharts veya Vega-Lite |
| Kayıtlı sorgulardan dashboard (sürükle-bırak kart yerleşimi) | 🟡 | Her kart = kayıtlı sorgu + görselleştirme ayarı |
| Dashboard filtreleri / parametreleri (tarih aralığı, plan…) | 🟡 | Kayıtlı sorgulardaki `:param` mekanizmasını kullanır |
| Otomatik yenileme ve sonuç cache'i | 🟡 | Prod'u yormamak için minimum yenileme aralığı |
| Dashboard'ları dışa aktarma (PNG / PDF) ve paylaşma (dosya olarak) | 🟢 | |
| Dashboard sorguları **her zaman read-only** çalışır | 🟢 | ADR-0004 katmanları aynen uygulanır; dashboard'dan yazma yok |
