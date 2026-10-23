# Yol haritası

Mockup: `docs/design/mockup.html`. Zorluk: 🟢 kolay · 🟡 orta · 🔴 zor.

## Durum (2026-10-24)

**Bitti:** Tauri 2 + React iskeleti, Material 3 stilleri, i18n (en), mock/Tauri API katmanı, workspace modeli ve
JSON kalıcılığı (Rust), bağlantı grupları ile gezgin (Groups/Environment görünümü, ortam filtresi), danger zone
çerçeve/rozet/şerit, durum çubuğu. **SQL sınıflandırıcı** (`src-tauri/src/classifier.rs`, `pg_query`, ADR-0010):
fail-closed, iç içe DML/kilit/yan etkili fonksiyon tespiti, risk bayrakları, bypass test seti; db-safety-reviewer
incelemesinden geçti, bulunan açıklar kapatıldı. 22 Rust + 8 frontend testi.

**Sıradaki (Faz 1 devamı), önerilen sıra:**
1. PostgreSQL bağlantısı (`tokio-postgres`), keychain'de şifre, read-only oturum ayarları. ADR-0010'daki zorunlu
   takipler: sınıflandırıcıyı her çalıştırmada çağır, `standard_conforming_strings = on` doğrula,
   `statement_timeout`, `BEGIN READ ONLY ... ROLLBACK`. Bitince db-safety-reviewer'a 3. katmanı incelet.
2. Yeni bağlantı / grup dialog'ları (kaydetme `upsert_*` command'ları ile).
3. Sekmeler + SQL konsolu (editör seçimi: Monaco vs CodeMirror 6, ADR yazılacak) + sonuç grid'i.
4. Write unlock akışı (süreli, sebep, audit log).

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
