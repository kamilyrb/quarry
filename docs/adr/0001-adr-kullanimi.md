# ADR-0001: Mimari kararları ADR olarak kaydetmek

- **Durum:** Kabul edildi
- **Tarih:** 2026-10-23
- **Karar verenler:** Kamil

## Bağlam

Proje büyük ölçüde Claude Code ile, birden fazla oturum ve agent üzerinden geliştirilecek.
Oturumlar arası bağlam kaybolabiliyor; "bunu neden böyle yapmıştık?" sorusunun cevabı repoda yazılı olmalı.

## Karar

Mimariyi, bağımlılıkları, güvenlik davranışını veya UX prensiplerini etkileyen her karar
`docs/adr/NNNN-baslik.md` olarak kaydedilir (şablon: `0000-template.md`). ADR'ler silinmez; değişen karar yeni ADR ile
"supersede" edilir. Kural `CLAUDE.md` içinde zorunlu olarak tanımlıdır; `adr-keeper` agent'ı bu işten sorumludur.

## Değerlendirilen alternatifler

- **Wiki / Notion:** koddan kopuk, agent'lar okuyamaz.
- **Sadece commit mesajları:** aranması zor, "neden" sorusunu taşımıyor.

## Sonuçlar

- Olumlu: Kararların gerekçesi kalıcı; yeni oturumlar/agent'lar bağlamı repodan okuyabilir.
- Olumsuz: Küçük bir yazım yükü.
