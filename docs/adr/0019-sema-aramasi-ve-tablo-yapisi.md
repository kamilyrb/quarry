# ADR-0019: Şema ağacında arama ve sanallaştırma; tablo yapısı ve DDL görünümü

- **Durum:** Kabul edildi
- **Tarih:** 2026-10-24
- **Karar verenler:** Kamil

## Bağlam

ADR-0014'teki şema ağacı her kategoride en fazla 500 nesne çiziyordu ("ağaç sanallaştırılana kadar") ve içinde
arama yoktu; binlerce tablolu bir veritabanında bir tabloyu bulmak zordu. Bir tablonun kolonları dışında yapısı
(index, constraint, referanslar, trigger) ve DDL'i hiçbir yerde görülemiyordu (Faz 2: "Tablo yapısı ve DDL").

## Karar

1. **Düz satır modeli + sanallaştırma.** Gezgin ağacı (gruplar / ortamlar → bağlantılar → şemalar → kategoriler →
   nesneler → kolonlar) saf bir fonksiyonla (`buildRows`) görünür satırların düz listesine çevrilir ve TanStack Virtual
   ile çizilir (grid'deki gibi, ADR-0013). 500 sınırı kalktı. Açık bir dal yüklenmemişse "Loading…" satırı çıkar ve
   yükleme o satırdan tetiklenir (eskisi gibi tembel).
2. **Arama:** Gezgindeki arama kutusu artık bağlantı adı / host **ve** nesne adını arar (`orders` ya da
   `public.orders`, büyük/küçük harf duyarsız). Sadece **yüklenmiş** şemalar aranır; arama için sunucuya sorgu
   gitmez (yeni bağlantı açmak ya da prod'da katalog taramak istemiyoruz). Nesnesi eşleşen bağlantı otomatik açılır
   ve altında sadece eşleşen yol görünür; adı eşleşen bağlantının ağacı tam kalır. Ortam filtresi nesne
   eşleşmelerine de uygulanır. Bağlantı satırı her zaman ortam etiketini ve prod kilidini gösterir; altındaki tüm
   satırlar da bağlantının ortam renginde bir sol şerit taşır, böylece kaydırınca bağlantı satırı ekrandan çıksa da
   bir `orders` eşleşmesinin prod'da mı dev'de mi olduğu görülür (db-safety-reviewer).
3. **Yapı sekmesi:** Bir tablo / view / sequence satırındaki "Structure" düğmesi (sequence'ta çift tık da) o
   ilişki için bir **structure sekmesi** açar (aynı ilişki için tekrar açmaz, mevcut sekmeye gider). İçerik:
   kolonlar (tip, null, default, identity, generated, collation, FK hedefi, yorum), index'ler, constraint'ler,
   bu tabloya gelen FK'ler, trigger'lar ve üretilmiş DDL.
4. **Backend:** `describe_relation(connection, oid)`, `src-tauri/src/db/structure.rs`. Sadece koddaki sabit katalog
   sorguları, ADR-0014'teki **read-only metadata bağlantısında** (pinned `search_path = pg_catalog, pg_temp`,
   `READ ONLY` transaction, zaman aşımları). Bu `search_path` sayesinde `format_type` ve `pg_get_*def` çıktısındaki
   her ad şema-nitelikli gelir. Boyut (`pg_relation_size`) ve satır sayısı gösterilmez: kilit almadan olmaz ve prod'u
   yormamak istiyoruz. Yapının tüm sorguları **tek bir `READ ONLY REPEATABLE READ` transaction'ında** çalışır, böylece
   kolonlar ve constraint'ler aynı andan gelir (bir migration ortasında yarım bir yapı gösterilmez). `pg_get_*def`
   fonksiyonları tabloda kısa bir `AccessShareLock` alır (`\d` ve `pg_dump` gibi); `ACCESS EXCLUSIVE` tutan bir
   migration varsa 5 sn `lock_timeout` ile temiz bir hata döner.
5. **DDL üretilir, dump edilmez.** `CREATE TABLE` kolonlar + yerel constraint'ler (`pg_get_constraintdef`) +
   `PARTITION BY`; constraint'e ait olmayan index'ler (`pg_get_indexdef`), trigger'lar (`pg_get_triggerdef`),
   devre dışı trigger için `DISABLE TRIGGER`, RLS açıksa `ENABLE` / `FORCE ROW LEVEL SECURITY` ve policy'lerin dahil
   olmadığını söyleyen bir yorum satırı (policy'siz tekrar oluşturulan tablo sahibi olmayanlara hiç satır göstermez),
   tablo ve kolon yorumları. View / materialized view `pg_get_viewdef`,
   sequence `pg_sequence`'tan. **Dışarıda kalanlar** (ekranda da yazılı): sahiplik, yetkiler, storage
   parametreleri, tablespace, RLS policy'leri, partition'lar, sequence sahipliği, foreign table seçenekleri.
   Bir entegrasyon testi üretilen DDL'i çalıştırıp yapıyı tekrar okur ve aynı DDL'in çıktığını doğrular.
6. **DDL hiçbir zaman buradan çalıştırılmaz:** "Copy" panoya kopyalar; "Open in console" yeni bir konsol sekmesine
   **metin olarak** koyar. Çalıştırmak normal konsol akışından geçer (sınıflandırıcı, read-only, onaylar, prod
   write unlock).

## Değerlendirilen alternatifler

- **Sunucu tarafında arama (`ILIKE` ile katalog sorgusu):** Yüklenmemiş bağlantılarda da bulur; ama aramak için
  bağlantı açmak ve her tuşta prod'a sorgu atmak demek. Önce yüklü şemalar; gerekirse sonra "tüm bağlantılarda ara"
  ayrı, açık bir eylem olur.
- **`pg_dump --schema-only`:** Tam ve doğru DDL; ama ayrı bir binary, sürüm uyumu, şifreyi ona geçirmek ve
  read-only katmanlarımızın dışında bir bağlantı demek. Üretilen DDL okumak ve kopyalamak için yeterli.
- **500 sınırını büyütmek:** Basit ama binlerce tabloda yine yavaş ve yine eksik.

## Sonuçlar

- Olumlu: Büyük şemalarda akıcı ağaç, nesne arama, tablo yapısı tek ekranda; DDL kopyalanabilir.
- Olumsuz / kabul edilen riskler: Arama yüklenmemiş bağlantıları kapsamaz. Üretilen DDL eksik olabilir
  (yukarıdaki liste); tam yedek ya da migration için kullanılmamalı. Yapı sorguları PostgreSQL 12+ varsayar
  (`attgenerated`); daha eski sunucuda yapı sekmesi hata gösterir.
- Takip edilmesi gerekenler: RLS policy'leri ve yetkiler, partition listesi, ağaçta klavye ile gezinme,
  tüm bağlantılarda sunucu taraflı arama, ER diyagramı (Faz 3) için aynı veriler.
