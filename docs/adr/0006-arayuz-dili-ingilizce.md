# ADR-0006: Uygulama arayüz dili İngilizce

- **Durum:** Kabul edildi
- **Tarih:** 2026-10-23
- **Karar verenler:** Kamil

## Bağlam

İlk mockup'lar Türkçeydi. Uygulama, ekip ve olası dış kullanıcılar tarafından kullanılacak. Ayrıca veritabanı
dünyasının terminolojisi (query, transaction, index, explain…) zaten İngilizce.

## Karar

- Uygulamadaki tüm metinler (menüler, dialog'lar, hata mesajları, uyarılar) **İngilizce**dir.
- Metinler en baştan bir i18n katmanından (`en.json` benzeri bir mesaj kataloğu) okunur, koda gömülmez.
  Başka dil şimdilik planlanmıyor ama eklemek ucuz olsun.
- Kod, identifier'lar ve commit mesajları zaten İngilizce (CLAUDE.md).
- ADR'ler ve iç dokümantasyon şimdilik Türkçe kalır.

## Sonuçlar

- Olumlu: Terminoloji tutarlı; ileride açık kaynak veya dış kullanıcı için engel yok.
- Olumsuz: i18n katmanı başta küçük bir ek iş.
