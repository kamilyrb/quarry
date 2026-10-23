# ADR-0013: SQL editörü (CodeMirror 6) ve sonuç grid'i (TanStack Virtual)

- **Durum:** Kabul edildi
- **Tarih:** 2026-10-24
- **Karar verenler:** Kamil

## Bağlam

CLAUDE.md editörü (Monaco / CodeMirror 6) ve sonuç grid'ini (Glide Data Grid / AG Grid) açık bırakmıştı. SQL konsolu
için ikisi de gerekiyor. Kısıtlar: uygulama offline çalışır ve CSP ağ erişimine izin vermez (ADR-0009); prod
"danger zone" görsel dili editöre ve grid'e de uygulanmalı (ADR-0004, ADR-0008); React 19 kullanıyoruz.

## Karar

1. **Editör: CodeMirror 6** (`@codemirror/*`, `@codemirror/lang-sql` PostgreSQL diyalekti).
   - Web worker gerektirmez; Tauri CSP ve offline paketleme ek iş istemez.
   - Modüler ve hafif. Statement vurgulama, hata işaretleme, ortam teması gibi süslemeler extension olarak eklenir.
   - Sözdizimi renkleri `app.css`'teki `--syn-*` token'larından gelir (açık/koyu tema ile birlikte değişir).
   - Bağlama duyarlı autocomplete (Faz 3) CodeMirror'ın completion API'si üstüne kendimiz yazılacak.
2. **Grid: TanStack Virtual** (`@tanstack/react-virtual`) + kendi `<table>`'ımız.
   - Sadece satır sanallaştırması kütüphaneden; tablo, hücre biçimleri (NULL, sayı, bool), seçim bizim.
   - Ortam renkleri ve ileride grid'de düzenleme (Faz 2, bekleyen değişiklikler, PK kontrolü) üzerinde tam kontrol.
3. **Konsol davranışı:**
   - ⌘↵ / Ctrl↵ imlecin bulunduğu statement'ı (seçim varsa seçimi) çalıştırır. Statement sınırları backend
     sınıflandırıcısından (`classify_sql`) gelir; byte ofsetleri UTF-16'ya çevrilir. Backend tek statement kabul eder
     (ADR-0011), konsol da tek statement gönderir.
   - Seçim kuralı **tahmin etmez**: aralıklar yarı açık (iki statement'ın birleştiği yerde sonraki seçilir), aynı
     satırda bir statement'ın hemen arkası o statement'tır, boş satırda ya da ilk statement'tan önce hiçbir şey
     çalışmaz. Onaylanan ve gönderilen metin, sınıflandırılan metinden kesilir; sınıflandırma sırasında editör
     değişirse çalıştırma iptal edilir. Aynı anda ikinci bir ⌘↵ yok sayılır.
   - Oturum ilk çalıştırmada açılır (`connect`); mod ve yetki uyarıları backend'in `SessionInfo`'sundan gösterilir.
     Oturum kapanmışsa (`not_connected`, ör. bağlantı düzenlendi) bir kez yeniden bağlanılıp tekrar denenir; statement
     o durumda hiç çalışmamıştır.
   - Read-only oturumda okuma olmayan statement **sunucuya gönderilmeden** engellenir ve nedeni gösterilir (backend
     zaten reddeder; bu sadece UX).
   - Risk bayrağı olan (WHERE'siz UPDATE/DELETE, DROP, TRUNCATE) her statement, staging'de her yazma / DDL, ve
     staging / prod'da yan etkili fonksiyon çağrısı (`pg_terminate_backend`, `nextval`...) çalıştırmadan önce onay
     ister (mockup `confirmWrite`). Prod'da yazma write unlock gelene kadar mümkün değil; unlock geldiğinde prod'daki
     her yazma veritabanı adı yazılarak onaylanacak (ADR-0004 §2).
   - Sunucu hatasındaki konum ve read-only ihlalindeki aralık editörde işaretlenir.

## Değerlendirilen alternatifler

- **Monaco:** VS Code hissi ve güçlü autocomplete altyapısı; ama birkaç MB, web worker'lar, CSP ve offline paketleme
  ek iş, prod teması için daha az esnek.
- **AG Grid Community:** Sıralama, kolon boyutlandırma, seçim hazır; ama ağır ve bazı özellikler (aralık seçimi, Excel
  export) Enterprise lisansında.
- **Glide Data Grid:** Canvas, çok hızlı; ama peer dependency React 18'de kalmış, React 19 resmi olarak desteklenmiyor.

## Sonuçlar

- Olumlu: Hafif paket, offline sorunsuz, güvenlik görsel dili editör ve grid'de tam kontrol altında.
- Olumsuz / kabul edilen riskler: Kolon boyutlandırma, sıralama, hücre seçimi, kopyalama gibi grid özelliklerini
  kendimiz yazacağız. Autocomplete'in tamamı bizim işimiz.
- Takip edilmesi gerekenler: Sonuç sayfalama (şimdilik 1000 satır sınırı, ADR-0011), EXPLAIN paneli, export,
  çoklu statement "hepsini çalıştır" (sırayla, her biri ayrı sınıflandırılarak).
