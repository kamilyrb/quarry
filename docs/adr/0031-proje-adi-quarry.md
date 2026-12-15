# ADR-0031: Proje adı Quarry

- **Durum:** Kabul edildi
- **Tarih:** 2026-12-15
- **Karar verenler:** Kamil

## Bağlam

Proje "SocViewer" adıyla, SOCRadar'ın bundle kimliği (`io.socradar.socviewer`) altında başladı. Artık kişisel bir
proje; adı şirkete bağlı kalmamalı ve genel amaçlı bir veritabanı aracı olduğunu anlatmalı. Proje GitHub'a (private)
taşınıyor, isim şimdi sabitlenmeli.

## Karar

- Ad **Quarry** (query + taş ocağı: veriyi kazıp çıkarmak). Arayüzde `Quarry`, paket/crate/identifier'da `quarry`.
- Tauri identifier `io.github.kamilyrb.quarry`; keychain servisi `dev.quarry.connection`.
- Mock ve mockup'lardaki şirket adları genel örneklerle değişti (`Acme Platform`, `*.acme.internal`).

## Değerlendirilen alternatifler

- **Güvenlik temalı adlar (Kalkan, Seatbelt, PgWard):** güvenlik bir özellik, ürünün kendisi değil; reddedildi.
- **Lode, Strata, Delve, Tabula, Rowboat, Datadeck:** iyi ama Quarry "query"ye en yakın olanı.

## Sonuçlar

- Olumlu: şirketten bağımsız kimlik; ad ne yaptığını sezdiriyor.
- Olumsuz / kabul edilen riskler: identifier değiştiği için uygulama veri dizini değişti
  (`workspace`, `history.db`, `audit.log` eski `io.socradar.socviewer` dizininde kalır) ve keychain servisi değiştiği
  için kayıtlı şifreler yeni sürümde görünmez. Geçiş kodu yazılmadı: tek kullanıcı, bağlantılar yeniden eklenir
  (ya da eski dizin elle kopyalanır).
- Takip edilmesi gerekenler: yok.
