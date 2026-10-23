# ADR-0007: Bağlantı grupları (iç içe klasörler)

- **Durum:** Kabul edildi
- **Tarih:** 2026-10-23
- **Karar verenler:** Kamil

## Bağlam

Gerçek kullanımda onlarca bağlantı oluyor: aynı projenin dev/staging/prod'u, farklı bölgeler, analytics DB'leri,
kişisel lokal DB'ler. Düz liste hızla okunmaz hale geliyor. Ortam etiketi (ADR-0004) "ne kadar tehlikeli" sorusunu
cevaplıyor, ama "hangi projeye ait" sorusunu cevaplamıyor.

## Karar

- Bağlantılar **gruplar** içinde tutulur. Gruplar **iç içe** olabilir (ör. `SOCRadar Platform / EU Region / prod-eu`).
- Bir bağlantı tam olarak bir gruba aittir. Gruplar sürükle-bırak ile düzenlenir.
- Grup ve ortam iki ayrı eksendir. Gezgin iki görünüm sunar:
  - **Groups:** grup ağacı. Her grup başlığında içindeki ortamların renkli noktaları görünür.
  - **Environment:** PROD / STAGING / DEV / LOCAL başlıkları altında, grup yolu ile birlikte.
  Ortam filtresi (chip'ler) iki görünümde de çalışır.
- Gruplar **paylaşılan ayarlar** taşıyabilir (SSH tüneli, varsayılan kullanıcı). Bağlantılar bunları miras alır ve
  isterse override eder. Güvenlik ayarları (read-only, ortam) **miras alınmaz**: her bağlantı kendi ortamını açıkça seçer.
- Bağlantı her yerde grup yolu ile gösterilir (`Payments / prod`). Sebep: iki farklı grupta `prod` adlı bağlantı
  olabilir ve yanlış prod'a bağlanmak da bir kaza türüdür.

## Değerlendirilen alternatifler

- **Etiket (tag) sistemi:** Esnek ama ağaç görünümü vermiyor. İleride gruplara ek olarak eklenebilir.
- **Sadece ortama göre gruplama:** Projeleri ayırmıyor.

## Sonuçlar

- Olumlu: Çok sayıda bağlantı yönetilebilir; SSH gibi tekrar eden ayarlar tek yerde.
- Olumsuz: Miras alınan ayarların hangi seviyeden geldiği UI'da açıkça gösterilmeli.
- Takip: Grup ağacının dışa aktarılması / ekip ile paylaşılması (şifresiz) ayrı bir karar olacak.
