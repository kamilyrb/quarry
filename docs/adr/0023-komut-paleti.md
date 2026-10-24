# ADR-0023: Komut paleti (⌘K)

- **Durum:** Kabul edildi
- **Tarih:** 2026-10-24
- **Karar verenler:** Kamil

## Bağlam

Üst çubuktaki "Search tables, queries or commands ⌘K" kutusu mockup'tan beri duruyordu ama hiçbir şey yapmıyordu.
Bu arada uygulamaya bağlantılar, şema ağacı, yapı sekmesi, ER diyagramı, Health ve kayıtlı sorgular eklendi; hepsine
klavyeden tek yerden ulaşmak gerekiyor (Faz 2: "Komut paleti").

## Karar

1. **Açılış:** ⌘K (Windows / Linux'ta Ctrl+K) ya da üst arama kutusuna tıklamak. Kısayol pencere seviyesinde,
   capture aşamasında yakalanır; SQL editörü odaktayken de çalışır. Açık bir dialog varken açılmaz.
2. **İçerik:** genel eylemler (aktif bağlantıda yeni konsol, şemayı yenile, yeni bağlantı, rail'lere git, tema),
   bağlantılar (konsolu açar), her bağlantının Health'i, **yüklenmiş** şemaların tabloları / view'ları / sequence'ları
   (yapı sekmesini açar) ve ER diyagramları, kayıtlı sorgular (açma dialogunu açar). Palet sunucuya sorgu göndermez:
   tablo listesi gezginde zaten yüklenmiş şemalardan gelir (ADR-0019'daki aramayla aynı kural); yüklü şema yoksa
   altta bu söylenir.
3. **Hiçbir giriş SQL çalıştırmaz.** En fazla bir sekme ya da dialog açar; kayıtlı sorgu açma dialogu (ADR-0022)
   bağlantı ve parametreleri yine sorar. Bağlantıya bağlı her girişte ortam etiketi (PROD, DEV…) görünür.
4. **Sıralama** (`src/features/palette/items.ts`, testli): ada göre önek > kelime başı > iç substring > harf
   dizisi (subsequence); detay metni (grup, host, klasör) sadece düz substring olarak sayılır, çünkü uzun bir detay
   üzerinde dağınık harfler neredeyse her şeyle eşleşir. Eşitlikte tür sırası: eylem, bağlantı, kayıtlı sorgu, tablo,
   diyagram, health. En fazla 50 sonuç. Klavye: ↑ ↓ Enter Esc.

## Değerlendirilen alternatifler

- **Hazır bir palet kütüphanesi (cmdk vb.):** Erişilebilirlik hazır gelir; ama bağımlılık, tema uyumu ve kendi
  sıralama kurallarımız için yine özelleştirme gerekir. Liste küçük ve basit.
- **Paletten sunucu tarafında tablo araması:** Yüklenmemiş bağlantıları da bulur; ama her tuşta prod'a sorgu ve
  bağlantı açmak demek (ADR-0019'daki aynı gerekçe).
- **Paletten "çalıştır" eylemleri (ör. kayıtlı sorguyu doğrudan çalıştır):** Hızlı ama güvenlik akışını (onaylar,
  ortam görünürlüğü) kısaltır. Yok.

## Sonuçlar

- Olumlu: Her ekran klavyeden iki üç tuşla açılır; üst çubuktaki ölü öğe çalışır hale geldi.
- Olumsuz / kabul edilen riskler: Yüklenmemiş bağlantıların tabloları palette çıkmaz. Fonksiyonlar ve kolonlar henüz
  listelenmez.
- Takip edilmesi gerekenler: son kullanılanlar, fonksiyon / kolon girişleri, geçmişten sorgu arama.
