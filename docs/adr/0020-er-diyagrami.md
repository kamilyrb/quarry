# ADR-0020: ER diyagramı

- **Durum:** Kabul edildi
- **Tarih:** 2026-10-24
- **Karar verenler:** Kamil

## Bağlam

Faz 3'teki "ER diyagramı (otomatik yerleşim)" öne alındı: kullanıcı bir şemadaki tabloları ve aralarındaki foreign
key'leri görsel olarak görmek istiyor. Gerçek veritabanlarında şemada yüzlerce / binlerce tablo olabilir; hepsini tek
seferde çizmek okunmaz ve yavaştır.

## Karar

1. **Veri:** `schema_graph(connection, schema)` (`src-tauri/src/db/graph.rs`): şemanın tablo / view /
   materialized view / foreign table'ları (partition'lar ve eklenti nesneleri hariç, gezgindeki gibi), kolonları
   (tip, null, PK, FK) ve şemada başlayan **ya da biten** tüm FK'ler (kolon sırası korunarak; partition kopyaları
   hariç). Üç sabit katalog sorgusu, ADR-0014'teki read-only metadata bağlantısında, tek bir `READ ONLY REPEATABLE
   READ` transaction'ında. Kullanıcı verisi okunmaz.
2. **Ne çizilir:** Şemada en fazla **80 tablo** varsa hepsi. Fazlaysa boş bir tuval ve "bir tablo seç" mesajı;
   kullanıcı **odak tablosu** seçer, o tablo ve FK ile 1–3 adım uzaklıktaki komşuları (iki yönde) çizilir. Başka
   şemadaki FK ucu kesik çizgili bir "stub" kutu olarak görünür. Kutuda anahtar kolonlar her zaman, diğerleri
   kutu başına toplam 12 kolona kadar listelenir ("+N more columns"); "Keys only" modu sadece PK/FK kolonlarını gösterir.
3. **Yerleşim:** `elkjs` (Eclipse Layout Kernel, EPL-2.0), `layered` algoritma, soldan sağa, ortogonal kenarlar.
   Büyük olduğu için ilk kullanımda dinamik `import()` ile yüklenir; ana pakete girmez.
4. **Arayüz:** Diyagram bir sekme (`kind: "diagram"`), şema başına bir tane. İki giriş: gezginde şema satırının
   üzerindeki düğme ve sol çubuktaki **Diagram** (tüm bağlantılar ortam sırasıyla; bir bağlantı açılınca şemaları
   yüklenir, gezginde açmakla aynı). SVG; tekerlekle yakınlaştırma,
   sürükleyerek kaydırma, sığdır. Kutuya tıklamak FK'lerini vurgular ve komşu olmayanları soluklaştırır; çift tık ya
   da "Structure" yapı sekmesini açar (ADR-0019); "Focus here" seçili tabloyu odak yapar. Diyagramdan SQL çalışmaz.
5. **Katalog okumalarında panic yok:** Bu iş sırasında testler gerçek bir hata buldu. `pg_get_*` fonksiyonları
   canlı katalog önbelleğini okur. Başka bir oturum okuma sırasında bir nesneyi silerse NULL döner. Kod bunu
   `String` olarak okuyunca panic oluyordu, ve release derlemesi panic'te uygulamayı kapatır (`panic = "abort"`).
   Tüm katalog satırları artık `try_get` ile okunur; okunamayan satır atlanır. Sunucu "cache lookup failed" gibi
   bir hata dönerse bu normal bir hata olarak gösterilir (Retry).

## Değerlendirilen alternatifler

- **Tüm şemayı her zaman çizmek:** Binlerce tabloda okunmaz ve ELK saniyeler sürer.
- **Dagre / d3-force:** Dagre bakımsız; force-directed yerleşim her açılışta farklı ve ER için dağınık. ELK'nin
  katmanlı yerleşimi FK yönünü takip eder ve deterministiktir.
- **Canvas / WebGL:** Çok büyük grafikler için daha hızlı; ama 80 tablo sınırında SVG yeterli, metin keskin,
  erişilebilirlik ve tema değişkenleri kolay.

## Sonuçlar

- Olumlu: Şema ilişkileri tek bakışta; büyük şemalarda odaklı keşif; yapı sekmesine geçiş.
- Olumsuz / kabul edilen riskler: Yeni bir bağımlılık (`elkjs`, ~1.5 MB, sadece diyagram açılınca yüklenir).
  80'in üstündeki şemalar ancak odakla görülebilir. Kolonlar arası değil, tablolar arası ok çizilir (kolonlar ok
  üzerindeki ipucunda).
- Takip edilmesi gerekenler: diyagramı PNG / SVG olarak dışa aktarma, kutuları elle taşıma ve yerleşimi saklama,
  kolon seviyesinde oklar, birden çok şemayı birlikte çizme.
