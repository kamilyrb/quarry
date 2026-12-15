# Quarry

DataGrip'ten ilham alan, cross-platform (macOS / Windows / Linux) masaüstü veritabanı istemcisi.
Bugün **PostgreSQL**; sırada MySQL / MariaDB ve MongoDB, sonra Elasticsearch, Cassandra… (ADR-0032).
Motorlar bir driver soyutlamasının arkasındadır; güvenlik kuralları her motorda geçerlidir.

## Temel ilke: güvenlik önce

Bu projenin varlık sebeplerinden biri, prod veritabanında kaza yapmayı zorlaştırmaktır.
Her özellik şu soruya cevap vermeli: *"Kullanıcı prod'da olduğunu anlıyor mu, ve yanlışlıkla yazabilir mi?"*

- Her bağlantının bir **ortam etiketi** vardır: `local` | `dev` | `staging` | `prod` (bkz. ADR-0004). Bağlantılar ayrıca iç içe **gruplar** içinde durur (ADR-0007); grup güvenlik ayarı taşımaz.
- `prod` bağlantılar **varsayılan olarak read-only** açılır. Yazma izni geçici ve açık bir kullanıcı eylemiyle verilir.
- Read-only koruması **tek katmanlı olamaz**: UI uyarısı + uygulama içi SQL sınıflandırma + PostgreSQL `READ ONLY` transaction. Detay: ADR-0004.
- Güvenlik davranışını değiştiren her PR `db-safety-reviewer` agent'ından geçmelidir.

## Teknoloji

- **Tauri 2** (Rust backend) + **React + TypeScript** (Vite) frontend: ADR-0002
- DB sürücüsü: `sqlx` / `tokio-postgres` (Rust tarafında; frontend asla doğrudan DB'ye bağlanmaz)
- SQL editörü: CodeMirror 6 (ADR-0013)
- Sonuç grid'i: TanStack Virtual + kendi tablomuz (ADR-0013)
- Şifreler: OS keychain (`keyring` crate). Diskte düz metin şifre **yasak**.

## Mimari karar kayıtları (ADR): ZORUNLU

`docs/adr/` altında tutulur. Kurallar:

1. Mimariyi, bağımlılıkları, güvenlik davranışını, veri formatını ya da UX prensibini etkileyen **her karar** bir ADR olarak kaydedilir.
2. Yeni ADR: `docs/adr/0000-template.md` kopyalanır ve sıradaki numara verilir (`NNNN-kisa-baslik.md`).
3. ADR'ler silinmez. Kararı değiştiren yeni ADR yazılır, eskisi `Superseded by ADR-XXXX` olarak işaretlenir.
4. `docs/adr/README.md` içindeki index her yeni ADR ile güncellenir.
5. Bir oturumda karar alındıysa, oturum bitmeden ADR yazılmış olmalı. Emin değilsen `adr-keeper` agent'ını kullan.

## Dizin yapısı (hedef)

```
docs/adr/        Mimari karar kayıtları
docs/design/     Tasarım prensipleri ve mockup'lar (referans: mockup.html)
docs/roadmap.md  Fazlar ve özellik zorlukları
src-tauri/       Rust backend (bağlantı, sorgu, güvenlik katmanı)
src/             React frontend
```

## Komutlar

```bash
npm run dev          # UI tarayıcıda, mock backend ile (http://localhost:1420)
npm run tauri dev    # native uygulama (cargo PATH'te olmalı)
npm test             # vitest
npm run typecheck
cd src-tauri && cargo test && cargo clippy --all-targets -- -D warnings
```

Rust Homebrew `rustup` ile kurulu: `export PATH="/opt/homebrew/opt/rustup/bin:$PATH"`.

## Çalışma şekli

- Dil: **uygulama arayüzü İngilizce** (ADR-0006, metinler i18n kataloğundan). Dokümantasyon ve ADR'ler Türkçe; kod, identifier ve commit mesajları İngilizce.
- Frontend, Tauri olmadan da tarayıcıda (Vite dev server, mock backend ile) çalışabilmeli; böylece UI hızlıca önizlenebilir.
- Güncel durum ve sıradaki adım: `docs/roadmap.md` başındaki "Durum" bölümü. Her oturum sonunda güncellenir.
- Agent'lar: `.claude/agents/` (`adr-keeper`, `rust-backend`, `frontend-ui`, `db-safety-reviewer`).
