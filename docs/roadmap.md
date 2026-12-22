# Yol haritası

Mockup: `docs/design/mockup.html`. Zorluk: 🟢 kolay · 🟡 orta · 🔴 zor.

## Durum (2026-12-15) — yeni oturum buradan devam eder

**Son değişiklik:** proje adı SocViewer → **Quarry** (ADR-0031), private GitHub reposu `kamilyrb/quarry`.
**Yeni yön (ADR-0032):** Quarry çoklu veritabanı aracı olacak. **Faz M adım 1 bitti** (driver soyutlaması,
ADR-0033); sıradaki **MySQL / MariaDB**,
sonra MongoDB. Faz 3 ve sonrası bunun üstüne yazılır.

**Bitti (Faz 1'in güvenlik çekirdeği ve temel iş akışı):**
- **İskelet:** Tauri 2 + React 19 + TS, Material 3 token'ları (`src/styles/app.css`), i18n (`src/i18n/en.json`),
  `src/api/` arkasında Tauri / mock API (tarayıcıda `npm run dev` mock ile çalışır), workspace JSON kalıcılığı,
  gruplarla gezgin, danger zone (çerçeve, rozet, şerit, durum çubuğu).
- **SQL sınıflandırıcı** (`src-tauri/src/classifier.rs`, `pg_query`, ADR-0010): fail-closed, iç içe DML / kilit /
  yan etkili fonksiyon tespiti, risk bayrakları.
- **Oturum ve çalıştırıcı** (`src-tauri/src/db/`, ADR-0011): read-only'de her statement tek başına `BEGIN READ ONLY`
  içinde (ayarlar `SHOW` ile doğrulanır, `search_path` sabitlenir, volatile kullanıcı kodu kontrolü, portal ile satır
  limiti, advisory lock kontrolü), uzak hostlarda zorunlu TLS, iptal sayacı, yetki uyarıları. Şifreler keychain'de,
  uygulama açıkken bellekte önbellek (`secrets.rs`).
- **Bağlantı / grup dialog'ları** (ADR-0012): zorunlu ortam, prod önerisi, Test connection, korumalı değişiklikte ad
  yazarak onay, bağlantı + şifre tek çağrıda. **Silme** (ADR-0017): korumalı bağlantı ad yazılarak; sadece boş grup.
- **SQL konsolu** (`src/features/console/`, ADR-0013): sekmeler, CodeMirror 6, ⌘↵ imleçteki statement, TanStack
  Virtual grid, iptal, hata konumu işaretleme, riskli statement onayı. **Grid** (ADR-0015): satır limiti seçimi,
  read-only okumalarda "daha fazla getir", kolon boyutlandırma, hücre/satır kopyalama.
- **Şema ağacı** (ADR-0014): ayrı, her zaman read-only metadata bağlantısı; şema → nesneler → kolonlar.
- **Write unlock** (ADR-0016): prod'da gerekçe + DB adı + 5/10/30 dk; her yazma ad yazılarak, kendi `READ WRITE`
  transaction'ında; sonrasında bağlantı yenilenir; `BEGIN`/`COMMIT`/`SET` engelli; JSONL audit log
  (`~/Library/Application Support/io.github.kamilyrb.quarry/audit.log`, 0600, fail closed).
- **Sorgu geçmişi + audit görüntüleyici** (ADR-0018): `history.db` (SQLite, 0600), backend her `execute_query`'yi
  kaydeder; staging/prod ve hassas statement'lar maskeli (`$n`, yorumsuz; maskelenemezse metin saklanmaz), art arda
  aynı sorgu katlanır, 10.000 kayıt sınırı. History paneli: arama, "bu bağlantı" filtresi, yeni konsolda açma,
  temizleme; Audit görünümü `audit.log`'u salt okunur listeler. Native uygulamada gerçek PostgreSQL ile denendi
  (prod kaydı maskeli, `history.db` 0600).
- **Şema arama + sanallaştırma, yapı sekmesi** (ADR-0019): gezgin düz satır listesi + TanStack Virtual (500 sınırı
  kalktı), arama yüklü şemalardaki nesneleri de bulur; tablo/view/sequence için structure sekmesi (kolonlar,
  index, constraint, gelen FK, trigger) ve üretilmiş DDL (kopyala / konsola koy, çalıştırmaz). DDL round-trip testi
  gerçek PostgreSQL'de.
- **ER diyagramı** (ADR-0020): şema başına diyagram sekmesi, `elkjs` ile otomatik yerleşim (lazy yüklenir); 80
  tablodan büyük şemada odak tablosu + 1–3 adım komşular; başka şemaya giden FK'ler stub kutu; tıkla-vurgula,
  çift tık yapı sekmesi. Girişler: gezginde şema satırı düğmesi ve sol çubuktaki Diagram. Katalog satırları artık
  `try_get` ile okunuyor (eşzamanlı DROP'ta panic → release'te uygulama kapanması düzeltildi).
- **Health çekirdeği** (ADR-0021): Insights rail → bağlantı başına Health sekmesi; XID / multixact wraparound,
  autovacuum, tablo bakımı (ölü satır, son vacuum / analyze, tetik noktaları, stale statistics), çalışan vacuum'lar,
  vacuum'u geride tutan oturum / prepared / slot'lar. Sadece istatistik görünümleri, kilitsiz, sorgu metni yok;
  yenileme elle ya da 30 sn+. Eşikler `src/features/health/assess.ts`'te.
- **Kayıtlı / parametreli sorgular** (ADR-0022): `history.db`'de `saved_queries`; konsolda ⌘S; Saved rail'i
  (klasör, arama, düzenle, sil); `:ad` parametreleri açma dialogunda doldurulur, değerler hep tırnaklı literal ya da
  NULL; sonuç yeni konsola metin olarak konur, çalışmaz.
- **Komut paleti** (ADR-0023): ⌘K / üst arama kutusu; eylemler, bağlantılar, yüklü şemaların tabloları ve
  diyagramları, Health, kayıtlı sorgular. Hiçbir giriş SQL çalıştırmaz; ortam etiketi her girişte.
- **Tahmini etkilenecek satır** (ADR-0024): yazma onay dialogunda `EXPLAIN` (ANALYZE yok) tahmini; kullanıcının
  oturumunda ayrı bir READ ONLY + ROLLBACK transaction'ında, açık kullanıcı transaction'ı varsa yapılmaz.
- **Export** (ADR-0025): sonuç panelindeki indirme düğmesi; CSV, TSV, JSON, Markdown, SQL INSERT; kopyala ya da
  native "Kaydet" dialogu (Rust tarafında açılır, dosya 0600). Kesilmiş sonuç ve kayıplı kolon (bytea, bilinmeyen
  tip) uyarıları. XLSX ve sunucu tarafı tam export yok.
- **Grid'de düzenleme** (ADR-0026): tek tablodan, PK'li sonuçlarda hücre düzenle / satır sil / satır ekle; SQL'i
  backend kurar (bind parametreleri, sınırsız tipe cast, pinned operatörler, ONLY), tek transaction, her statement
  tam 1 satır ve yüklenen değer hâlâ aynı olmalı; önizleme = çalışan SQL. Prod'da sadece unlock + DB adı + audit.
  Bu iş sırasında sonuç panelinin uzun sonuçlarda bütünüyle kaydığı eski bir CSS hatası da düzeltildi.
- **Sayfalama ve tam export** (ADR-0027): SELECT sonuçları ilk / önceki / sonraki sayfa (OFFSET/LIMIT ile yeniden
  çalıştırma); export'ta "All rows" CSV / TSV (COPY akışı) ve JSON'u doğrudan dosyaya yazar. Her yeniden çalıştırma
  read-write oturumda da READ ONLY transaction + volatile kontrolüyle.
- **SSH tüneli** (ADR-0028): grubun bastion'ı üzerinden, sistem `ssh` ile bağlantı başına `ssh -W` (yerel port
  yok); BatchMode, StrictHostKeyChecking=yes, agent/X11 yönlendirmesi kapalı; tünelde de TLS zorunlu. Durum çubuğu
  sadece gerçekten tünelden geçen oturumda "via SSH" der. Gerçek bir bastion'la denenmedi (testler sahte ssh ile).
- **Özel CA ile TLS** (ADR-0029): bağlantı başına PEM dosyası (Safety sekmesi, native dosya seçici); seçilince sadece
  o CA'lara güvenilir (sistem kökleri kapalı), host adı her zaman doğrulanır. CA değişikliği hedef değişikliği gibi:
  korumalı bağlantıda ad yazılarak, saklı şifre yeni CA'ya taşınmaz. SSL'li gerçek bir sunucuyla denenmedi.
- **XLSX export** (ADR-0030): `rust_xlsxwriter` ile Rust'ta; yüklü satırlar ve "All rows" (READ ONLY yeniden
  çalıştırma, constant-memory; kayıpsız çözülemeyen tipler sunucuda `::text`; zip transaction kapanınca). Boolean /
  sayı tipli, int8 / numeric sadece 15 basamakta tamsa sayı, tarih dahil gerisi metin (formül olmaz). Excel sınırları
  (satır, kolon, 32.767 karakter) hata verir, kesmez. db-safety-reviewer'dan geçti. Native uygulamada
  yüklü satırlarla denendi (native "Kaydet" dialogu dahil); "All rows" XLSX da native'de denendi.
  Bilinen risk: temp dizini dolarsa `rust_xlsxwriter` panic eder → uygulama kapanır (upstream).
- **Driver soyutlaması** (ADR-0032, ADR-0033; `src-tauri/src/driver.rs`): `Driver` trait'i (bağlan, oturum bilgisi,
  çalıştır, iptal, metadata ağacı, write unlock) + motor üzerinden dispatch eden `driver::Session` enum'u;
  `classify` / `mask` / `capabilities` motor başına. Bağlantıda `engine` alanı (yoksa `postgres`). İsteğe bağlı
  özellikler (`estimate`, `health`, `grid-edit`, `diagram`, `structure`, `paging`, `full-export`) yetenek listesinde;
  backend yeteneği olmayan motoru reddeder, frontend `supports()` ile gizler (`list_engines`). Davranış değişmedi;
  PostgreSQL kodu `db/` altında yerinde. db-safety-reviewer'dan geçti.
- **Claude Code için MCP server** (ADR-0034): ayrı stdio binary `quarry-mcp` (`src-tauri/src/mcp.rs`, `rmcp`);
  araçlar `list_connections` / `search_schema` / `describe_table` / `run_query`. Bağlantı başına `ai_access`
  (off / schema / read, varsayılan off; Safety sekmesi); korumalı bağlantıda yükseltmek ad yazarak, değişiklik
  audit log'a. MCP oturumu her zaman read-only açılır (`read_only = true` zorlanır), sorgular History'de "MCP"
  işaretli (`history.db` `source` kolonu). Workspace'i ve keychain'i okur, yazmaz. Dosya düzenlenerek açılmasın
  diye MCP sadece uygulamanın keychain'e yazdığı izinle (`ai-grant:<id>`: seviye + hedef + bastion) birebir eşleşen
  bağlantıyı kullanır. db-safety-reviewer'dan geçti (dosyaya güvenme bulgusu bu izinle kapatıldı). Gerçek PostgreSQL'de testli;
  2026-11-10'da yazıldı, 2026-12-15'te driver soyutlamasının üstüne taşındı (izin artık motoru da içerir);
  Claude Code'a bağlanıp gerçek bir soruyla denenmedi. Kurulum: `cd src-tauri && cargo build --release --bin
  quarry-mcp`, sonra `claude mcp add quarry -- <repo>/src-tauri/target/release/quarry-mcp`.
- **Ask paneli** (ADR-0035): konsolun yanında panel (`src/features/ask/`): Ask / Explain SQL / Fix error (Read seviyesinde model salt okunur sorguyu kendi çalıştırıp sonucu yazar, çalıştırdığı SQL'i gösterir; Schema seviyesinde yalnızca SQL verir),
  akan cevap, SQL blokları için "Insert into editor" (SQL'i hiçbir zaman kendi çalıştırmaz). Backend
  `src-tauri/src/ask.rs`: küçük `Provider` arayüzü, tek uygulama Claude Messages API (`ask/anthropic.rs`,
  varsayılan model `claude-opus-5-5`, model ve uç nokta ayarlanabilir). Araç döngüsü Rust'ta ve MCP ile aynı
  `mcp::Tools` fonksiyonlarını çağırır (seviye, mühürlü izin, zorunlu read-only, sunucu dosyası reddi; History'de
  "Ask" işaretli). API anahtarı yalnızca keychain'de, hedefle (sağlayıcı + uç nokta) birlikte mühürlü: hedef
  değişince anahtar yeniden girilir. AI erişimi açık bağlantı varken hedef değişimi önce audit log'a yazılır
  (yazılamazsa kaydedilmez). Korumalı bağlantıda bir hedefle ilk kullanım bağlantı adı yazılarak onaylanır (backend
  zorlar, audit'e yazılır). db-safety-reviewer'dan geçti. Tarayıcıda mock ile denendi; **native uygulamada ve gerçek
  Claude API ile denenmedi** (testler HTTP'yi yerel sahte sunucuyla dener).
  **Varsayılan sağlayıcı Claude Code** (ADR-0036, `ask/claude_code.rs`): panel makinedeki `claude`'u alt süreç olarak
  başlatır (VS Code eklentisi gibi), API anahtarı ve API ücreti yok. Claude Code yalnızca `quarry-mcp`'nin
  araçlarını görür (yerleşik araç, kullanıcı ayarı, başka MCP server yok). Araçları uygulama kendi içinden, sekmenin
  bağlantısı için bir Unix soketinden sunar; `quarry-mcp --connect` yalnızca borudur ve keychain'i okumaz. Bayraklar ve araç listesi gerçek Claude Code 2.1.347 ile denendi (araç çağrısız tek
  soru); gerçek bir bağlantıyla uçtan uca denenmedi.
  **Explorer'da AI işareti:** AI erişimi açık bağlantıların yanında küçük simge (seviye ipucunda); Ask paneli o
  bağlantı için cevap yazarken "Ask", Claude Code MCP ile son 2 dakikada sorgu çalıştırdıysa "MCP" olarak yanar
  (`get_ai_activity`, yalnızca gösterim). MCP server ayrı program olduğu için uygulama onu yalnızca History'den
  görür: `schema` seviyesindeki aramalar görünmez.
- Geliştirme derlemeleri `QUARRY_SIGN_IDENTITY` verilince imzalanır (ADR-0037), keychain bir kez sorar.
- **Veritabanı proxy'leri** (ADR-0038): bağlantı ayarında AlloyDB Auth Proxy ya da Cloud SQL Auth Proxy seçilir
  (instance + ağ). Quarry proxy'yi bağlanırken kendisi başlatır, oturum kapanınca öldürür; yerel port açılmaz
  (özel dizinde Unix soketi), serbest komut yoktur. Proxy hedefin parçasıdır: korumalı bağlantıda değişmesi onay
  ister, AI mührü onu içerir. Unix'e özel; IAM ile giriş yok. Gerçek Google proxy'siyle henüz denenmedi.
- **Editörde şema tamamlama:** yazarken tablo, view, şema, fonksiyon ve sorgudaki tabloların kolonları (alias ile de)
  açılır listede. Konsoldaki ilk tamamlama, Explorer'da bağlantıyı açmak gibi, bağlanıp şemayı yükler (aynı
  read-only kurallarıyla); yüklenemeyen şema yalnızca Ctrl-Space ile yeniden denenir. Ask cevaplarındaki SQL
  kutuları editörün renkleriyle boyanır. Hayalet metin Faz 3'te bekliyor.
- Testler: **150 Rust** (bir kısmı gerçek PostgreSQL ister, yoksa atlanır) + **100 frontend**. Tüm ADR'ler kabul edildi
  (0001–0038). Native uygulama gerçek PostgreSQL ile uçtan uca denendi (bağlantı, keychain, konsol, şema ağacı).

**Sıradaki (önerilen sıra):**
0. **Faz M, adım 2: MySQL / MariaDB** (kendi ADR'ı). İlk iş: motor bağımsız güvenlik mantığını (mod kararı, unlock
   durumu, prod yazmasında onay + audit) `db::Session`'dan ortak katmana al (ADR-0033 §4), sonra driver'ı yaz; motor
   değişikliğinin açık reddi ve read-only garanti gücü uyarısı da bu adımda.
1. Native uygulamada denendi (2026-10-30): yapı sekmesi, ağaç araması, ER diyagramı, komut paleti, satır tahmini,
   export (XLSX, "All rows", native "Kaydet"), grid düzenleme, sayfalama, Health. Denenmedi: kayıtlı sorgular; SSH
   tüneli gerçek bir bastion'la, özel CA SSL'li bir sunucuyla (ör. RDS).
2. **Ask panelini native uygulamada denemek:** `cd src-tauri && cargo build --bin quarry-mcp`, sonra
   `npm run tauri dev`; AI erişimi açık bir bağlantıda soru sor (Claude Code girişiyle, anahtar gerekmez). Takipler
   ADR-0036'da (`quarry-mcp`'yi pakete eklemek) ve ADR-0035'te (OpenAI uyumlu sağlayıcı, ek istemler).
2a. MCP'yi Claude Code'a bağlayıp gerçek sorularla denemek ("son 1 ayda SSL kaydı olan company'ler"); takipler
   ADR-0034'de (History'de MCP filtresi, `.app` paketine binary, şirket sözlüğü).
   İnceleme bulguları kapatıldı (mühürlü izin, dosyadaki seviyeye güvenmeme, sunucu dosyası fonksiyonları);
   kalan riskler ADR-0034'te. 2026-12-15'te gerçek macOS keychain ile uçtan uca denendi (Claude Code'dan `list_connections` ve `run_query`,
   local bağlantı, `read`); saldırı senaryoları (önceden yerleştirilmiş öğeler) gerçek keychain'de denenmedi.
3. Faz 2 bitti (kod imzalama ve dağıtım en sona alındı, "Son" bölümü); açık kalan: client sertifikası (mTLS).
4. Faz 3 (aşağıdaki tablo). Fikir kaynağı: `github.com/rust-dd/rsql` (MIT; aynı yığın, güvenlik
   katmanları yok) — autocomplete, export, DDL, EXPLAIN görüntüleyici için koduna bakılabilir.

**Çalışma notları (yeni oturum için):**
- Rust: `export PATH="/opt/homebrew/opt/rustup/bin:$PATH"`. Kontroller: `cd src-tauri && cargo fmt && cargo clippy
  --all-targets -- -D warnings && cargo test`; frontend `npm run typecheck && npm test`.
- Entegrasyon testleri için **geçici PostgreSQL** (kullanıcının Postgres.app sunucusuna dokunmaz; unix soket kapalı,
  sadece TCP 55432). Şema oluşturup silen testler `SCHEMA_DDL` kilidiyle sırayla çalışır (bkz. `db/tests.rs`):
  `pg_ctl -D <scratch>/pgdata -o "-p 55432 -k '' -c listen_addresses=localhost" start` (Postgres.app 16 binary'leri,
  `initdb -U postgres --pwfile` ile şifre `testpw`), sonra
  `QUARRY_TEST_PG=postgres://postgres:testpw@localhost:55432/postgres cargo test`.
  Bu sunucuda `log_statement = all` açık ve `public.users` (2500 satır) var.
- Güvenlik davranışı değişen her iş `db-safety-reviewer`'dan geçer; inceleme ajanlarına **dblink / postgres_fdw yasak,
  sadece port 55432** kuralı açıkça verilmeli (bir kez dblink unix soket üzerinden başka sunucuya yazdı).
- `npm run tauri dev` Rust dosyası değişince (testler dahil) yeniden derler; imza değiştiği için macOS keychain her
  derlemede bir kez sorar (Apple Developer hesabı yok; imzalama Faz 2 notunda). Native pencereyi Claude süremez
  (ekran kaydı/erişilebilirlik izni yok): native testler Kamil'in tıklaması + sunucu logu ile yapıldı.
- Kamil'in kararları: tasarım şimdilik mevcut haliyle (sadeleştirme keşifleri `docs/design/mockup-v2-compact.html`,
  `mockup-v3-layout.html`); prod'da tehlikeli yetkili rol reddedilmez, uyarılır; read-only'de sadece volatile kullanıcı
  kodu engellenir; Touch ID imzalı sürüme kadar yok.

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
| Grid'de düzenleme, bekleyen değişiklikler, SQL önizleme ✅ | 🟡 | ADR-0026; PK yoksa düzenleme kapalı |
| Tablo yapısı ve DDL ✅ | 🟡 | ADR-0019; üretilen DDL'de yetki, sahiplik, policy, partition yok |
| Sorgu geçmişi ✅, kayıtlı ve parametreli sorgular ✅ | 🟢 | Lokal SQLite (ADR-0018, ADR-0022) |
| Komut paleti (⌘K) ✅ | 🟢 | ADR-0023 |
| Export: CSV, JSON, SQL INSERT, Markdown ✅, XLSX ✅ | 🟢 | ADR-0025, ADR-0027 (tüm satırlar), ADR-0030 (XLSX) |
| SSH tüneli ✅, SSL (özel CA) ✅ | 🟡 | ADR-0028: sistem `ssh -W`; ADR-0029: bağlantı başına CA (sabitleme). Client sertifikası (mTLS) henüz yok |
| Audit log, write unlock, onay akışları ✅ | 🟢 | Audit görüntüleyici History panelinde |
| **Health çekirdeği** ✅ (Insights, ADR-0021): XID wraparound riski (veritabanı + tablo), tabloların vacuum / analyze durumu, ölü satır oranı, autovacuum eşiğine kalan, çalışan vacuum'lar | 🟡 | `pg_stat_user_tables`, `pg_stat_progress_vacuum`, `age(relfrozenxid)`. Faz 4'ün ilk dilimi öne alındı: prod güvenliğiyle doğrudan ilgili |
| Tahmini etkilenecek satır sayısı ✅ | 🟡 | ADR-0024; EXPLAIN tahmini, kesin sayı değil. UI bunu "tahmin" olarak söylemeli |

## Faz M: Çoklu veritabanı (ADR-0032) — sıradaki

| Özellik | Zorluk | Not |
|---|---|---|
| Driver soyutlaması, yetenek listesi, bağlantıda `engine` alanı ✅ | 🔴 | ADR-0033. Davranış değişmez; mevcut testler aynen geçmeli. `db-safety-reviewer`'dan geçer |
| MySQL / MariaDB | 🔴 | Kendi ADR'ı. `START TRANSACTION READ ONLY` + fail-closed sınıflandırıcı; DDL örtük commit ve `TEMPORARY` tablolar test edilmeli |
| MongoDB | 🔴 | Kendi ADR'ı. JS çalıştırmayan konsol, okuma komutu izin listesi, belge görünümü (önce mockup) |
| Elasticsearch, Cassandra ve diğerleri | 🔴 | Her biri kendi ADR'ıyla |
| Motor başına read-only garanti gücü ve UI uyarısı | 🟡 | Garanti tam değilse prod'da kalıcı uyarı, read-only kullanıcı önerisi |

## Faz 3: Akıllı özellikler

| Özellik | Zorluk | Not |
|---|---|---|
| Şema tamamlama (tablo, kolon, alias'tan kolon) ✅ | 🟢 | Yüklü şemadan, model yok; `src/features/console/complete.ts` |
| Bağlama duyarlı autocomplete (CTE, alt sorgu, virgüllü FROM) | 🔴 | Yarım yazılmış SQL'i tolere eden bir parser gerekiyor |
| Hayalet metin (model destekli satır içi tamamlama) | 🔴 | Otomatik olanı hızlı model ister (API ücreti) ve her duraklamada SQL + şema dışarı gider: ADR + güvenlik incelemesi şart. Ara yol: kısayolla tetiklenen "sorguyu tamamla", Ask panelinin izin yolundan (ADR-0035/0036) |
| Görsel EXPLAIN ve index önerisi | 🟡 | `EXPLAIN (ANALYZE, FORMAT JSON)` |
| ER diyagramı (otomatik yerleşim) ✅ | 🟡 | `elkjs`, ADR-0020 |
| Ortamlar arası şema karşılaştırma | 🔴 | Diff + migration üretimi |

## Faz 4: Performans ve sağlık içgörüleri (sonra)

Insights rail'inde, Faz 2'deki Health çekirdeğinin üstüne. Hepsi okuma tabanlı, yani prod'da güvenle kullanılabilir.
Ortak kurallar: boyutlar kilit almadan `pg_class` tahminlerinden; yenileme elle (otomatik yenileme isteğe bağlı,
en az 30 sn); `pg_stat_activity` sorgu metinleri sadece ekranda, diske asla; rolde `pg_monitor` yoksa eksik görünen
veri ekranda söylenir; her metrikte yeşil / sarı / kırmızı eşik.

| Özellik | Zorluk | Not |
|---|---|---|
| Aktif oturumlar, uzun sorgular, idle in transaction, bağlantı kullanımı | 🟡 | `pg_stat_activity`, `max_connections` |
| Kilitler ve bloklama zincirleri | 🟡 | `pg_locks` + `pg_blocking_pids()` |
| Oturum cancel / kill | 🟡 | Kill, prod'da yazma gibi korunur (onay + audit) |
| Index sağlığı: kullanılmayan, kopya, geçersiz index'ler | 🟡 | `pg_stat_user_indexes`, `pg_index.indisvalid` |
| Replication gecikmesi, WAL tutan pasif slot'lar | 🟡 | `pg_stat_replication`, `pg_replication_slots`; replica'da farklı görünümler |
| Genel göstergeler: cache hit, temp dosya, deadlock, istatistik sıfırlanma zamanı | 🟢 | `pg_stat_database` |
| En yavaş / en sık sorgular | 🟡 | `pg_stat_statements` eklentisi kurulu olmalı |
| **Tablo bazlı sağlık**: yapı sekmesinde "Health" bölümü (vacuum / analyze geçmişi, ölü satır ve tetik noktası, tabloya özel autovacuum ayarları, seq / index scan ve HOT update oranı, index kullanımı, tahmini bloat); Health listesinden çift tıkla açılır | 🟡 | `pg_stat_user_tables`, `pg_stat_user_indexes`, `reloptions` |
| Bloat tahmini | 🟡 | İstatistik tabanlı tahmin; kesin ölçüm (`pgstattuple`) tabloyu tarar, prod'da yok |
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

## Son: Dağıtım (Apple / Windows hesapları gerektiren işler)

Kamil'in kararı (2026-10-30): hesap ve dağıtım işleri en sona.

| Özellik | Zorluk | Not |
|---|---|---|
| Kod imzalama ve dağıtım (macOS / Windows) | 🟡 | Apple Developer hesabı gerekir (şimdilik yok). İmzayla: keychain her dev derlemesinde sormaz, Touch ID'li keychain (Data Protection, `RequireUserPresence`) ve prod write unlock'ta Touch ID / Windows Hello mümkün olur |
| Uygulama adı değişikliği ✅ | 🟢 | ADR-0031: Quarry. Eski `io.socradar.socviewer` verisi ve keychain şifreleri taşınmadı |

