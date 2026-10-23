# ADR-0005: Tasarım dili olarak Material 3

- **Durum:** Kabul edildi
- **Tarih:** 2026-10-23
- **Karar verenler:** Kamil

## Bağlam

İlk mockup (`docs/design/mockup-v1-danger-zone.html`) sadece prod güvenlik akışını gösteriyordu ve görsel olarak düzdü.
Tutarlı, açık/koyu temayı destekleyen ve hazır bileşen kalıpları olan bir tasarım diline ihtiyaç var.

## Karar

- UI, **Material 3** (Material You) prensiplerini takip eder: renk rolleri (`surface`, `primary`, `secondary-container`…),
  navigation rail, tonal/filled/outlined butonlar, chip'ler, segmented button, dialog'lar, snackbar.
- Renkler CSS değişkeni olarak tanımlanır; koyu ve açık tema aynı token isimlerini kullanır.
- **Ortam renkleri (local/dev/staging/prod) Material paletinden bağımsızdır** ve her temada ayrı tanımlanır.
  Prod kırmızısı, Material `error` rengiyle karıştırılmaz.
- Yazı tipleri: Roboto Flex (UI), JetBrains Mono (kod ve grid). Uygulamada lokal olarak paketlenir.
- İkonlar: Material Symbols Rounded.
- Referans ekran: `docs/design/mockup.html`.

## Değerlendirilen alternatifler

- **JetBrains / DataGrip benzeri yoğun IDE görünümü:** Tanıdık ama eski hissettiriyor ve tema sistemi yok.
- **Fluent / shadcn tarzı minimal:** Modern, ama prod uyarıları için güçlü renk rollerini kendimiz tasarlamamız gerekir.

## Sonuçlar

- Olumlu: Hazır bileşen kalıpları ve tutarlı açık/koyu tema.
- Olumsuz: Material'in boşluklu yapısı veri yoğun ekranlar için fazla ferah olabilir; grid ve ağaçta sıkı (dense) varyantlar kullanılır.
- Takip: React tarafında bileşen kütüphanesi seçimi (MUI v6 mı, kendi token'larımızla Radix + CSS mi) ayrı bir ADR ile yapılacak.
