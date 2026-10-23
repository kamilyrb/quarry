# ADR-0008: Danger zone görsel dilinin yumuşatılması

- **Durum:** Kabul edildi (ADR-0004'ün "Prod danger zone görsel dili" bölümünü günceller)
- **Tarih:** 2026-10-23
- **Karar verenler:** Kamil

## Bağlam

ADR-0004'teki ilk uygulama (kalın kırmızı çerçeve, kırmızı üst bar, doygun kırmızı şerit, editör ve grid'de kırmızı ton)
tasarımı bozuyordu. Çok fazla kırmızı bir süre sonra göz yoruyor ve uyarı körlüğüne yol açıyor.

## Karar

Prod'un **her an fark edilmesi** hedefi aynı kalır; yoğunluk azaltılır:

- Pencere çerçevesi **2px**, ortam rengi %75 opaklıkta. Write unlock'ta ince sarı-kırmızı şerit desen.
- Üst bar **nötr** kalır. Ortam bilgisini doygun renkli **rozet** taşır (`PROD · READ-ONLY`).
- Uyarı şeridi **tonal**: ortam rengi ~%13 karışımlı arka plan, normal metin rengi; sadece ikon, başlık ve buton ortam renginde.
- Editörde çok hafif ton (%3), grid'de ton yok.
- Sekmelerin üst çizgisi, durum çubuğundaki rozet ve gezgindeki kilit ikonu aynen kalır.
- Onay dialog'ları (unlock, prod'a yazma) kırmızı vurgusunu korur: bunlar nadir ve bilinçli anlar.

## Sonuçlar

- Olumlu: Prod hâlâ çerçeve, rozet, şerit ve sekme rengiyle dört yerden belli; ekran daha sakin.
- Olumsuz: Tonal şerit, doygun şeride göre daha az "bağırıyor". Kullanıcı testinde yetersiz kalırsa çerçeve kalınlığı ayarlanabilir.
