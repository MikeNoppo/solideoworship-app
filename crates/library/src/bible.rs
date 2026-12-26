use std::fmt;
use std::io::BufRead;

use rusqlite::OptionalExtension;
use sdw_core::bible::{Book, Passage, Reference, Verse};

use crate::songs::match_expression;
use crate::zefania::ZefaniaReader;
use crate::{Error, Library};

pub const PASSAGE_LIMIT: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BibleId(i64);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BibleSummary {
    pub id: BibleId,
    pub abbreviation: Box<str>,
    pub title: Box<str>,
    pub verses: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BibleBook {
    pub book: Book,
    pub chapters: Vec<(u16, u16)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerseHit {
    pub reference: Reference,
    pub text: Box<str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParallelMatch {
    Aligned,
    NumberingDiffers,
    Missing,
}

impl fmt::Display for BibleSummary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.title.eq_ignore_ascii_case(&self.abbreviation) {
            f.write_str(&self.abbreviation)
        } else {
            write!(f, "{} — {}", self.abbreviation, self.title)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportReport {
    pub bible: BibleSummary,
    pub verses: u32,
    pub skipped: u32,
}

impl Library {
    pub fn bibles(&self) -> Result<Vec<BibleSummary>, Error> {
        let bibles = self
            .conn
            .prepare_cached(
                "SELECT id, abbreviation, title, \
                 (SELECT COUNT(*) FROM verses WHERE bible_id = bibles.id) \
                 FROM bibles ORDER BY abbreviation COLLATE NOCASE",
            )?
            .query_map([], |row| {
                Ok(BibleSummary {
                    id: BibleId(row.get(0)?),
                    abbreviation: row.get::<_, String>(1)?.into_boxed_str(),
                    title: row.get::<_, String>(2)?.into_boxed_str(),
                    verses: row.get(3)?,
                })
            })?
            .collect::<Result<_, _>>()?;

        Ok(bibles)
    }

    pub fn import_zefania(
        &mut self,
        source: impl BufRead,
        abbreviation: &str,
    ) -> Result<ImportReport, Error> {
        let abbreviation = abbreviation.trim();

        if abbreviation.is_empty() {
            return Err(Error::EmptyAbbreviation);
        }

        let (mut reader, title) = ZefaniaReader::open(source)?;
        let title = title.as_deref().map_or(abbreviation, str::trim);

        let transaction = self.conn.transaction()?;

        let exists = transaction
            .query_row(
                "SELECT 1 FROM bibles WHERE abbreviation = ?1",
                [abbreviation],
                |_| Ok(()),
            )
            .optional()?;

        if exists.is_some() {
            return Err(Error::BibleExists(abbreviation.into()));
        }

        transaction.execute(
            "INSERT INTO bibles (abbreviation, title) VALUES (?1, ?2)",
            (abbreviation, title),
        )?;
        let id = transaction.last_insert_rowid();

        let mut verses = 0u32;
        let mut duplicates = 0u32;

        {
            let mut insert = transaction.prepare_cached(
                "INSERT OR IGNORE INTO verses (bible_id, book, chapter, verse, text)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;

            while let Some(verse) = reader.next_verse()? {
                let inserted =
                    insert.execute((id, verse.book, verse.chapter, verse.number, verse.text))?;

                if inserted == 0 {
                    duplicates += 1;
                } else {
                    verses += 1;
                }
            }
        }

        if verses == 0 {
            return Err(Error::EmptyBible);
        }

        transaction.execute(
            "INSERT INTO verses_fts (rowid, text)
             SELECT (bible_id << 40) | (book << 32) | (chapter << 16) | verse, text
             FROM verses WHERE bible_id = ?1",
            [id],
        )?;

        transaction.commit()?;

        Ok(ImportReport {
            bible: BibleSummary {
                id: BibleId(id),
                abbreviation: abbreviation.into(),
                title: title.into(),
                verses,
            },
            verses,
            skipped: duplicates + reader.skipped(),
        })
    }

    fn passage(&self, bible: BibleId, reference: &Reference) -> Result<Passage, Error> {
        let translation = self.abbreviation(bible)?;
        let verses = self.verses(
            bible,
            reference.book(),
            reference.bounds(),
            PASSAGE_LIMIT + 1,
        )?;

        if verses.len() > PASSAGE_LIMIT {
            return Err(Error::PassageTooLong {
                limit: PASSAGE_LIMIT,
            });
        }

        Passage::new(reference.clone(), &translation, verses).ok_or(Error::NotFound)
    }

    pub fn passage_with_parallel(
        &self,
        bible: BibleId,
        parallel: Option<BibleId>,
        reference: &Reference,
    ) -> Result<(Passage, ParallelMatch), Error> {
        let passage = self.passage(bible, reference)?;
        let Some(parallel) = parallel else {
            return Ok((passage, ParallelMatch::Aligned));
        };
        let translation = self.abbreviation(parallel)?;
        let requested = reference.bounds().0;
        let start = self.covering_start(parallel, reference.book(), requested)?;
        let end = self.covered_end(bible, &passage)?;
        let verses = self.verses(parallel, reference.book(), (start, end), usize::MAX)?;
        let passage = passage.with_parallel(&translation, verses);

        let found = if passage.parallel().is_none() {
            ParallelMatch::Missing
        } else if start != requested
            || self.last_verses(bible, passage.reference())?
                != self.last_verses(parallel, passage.reference())?
        {
            ParallelMatch::NumberingDiffers
        } else {
            ParallelMatch::Aligned
        };

        Ok((passage, found))
    }

    fn abbreviation(&self, bible: BibleId) -> Result<String, Error> {
        self.conn
            .query_row(
                "SELECT abbreviation FROM bibles WHERE id = ?1",
                [bible.0],
                |row| row.get(0),
            )
            .optional()?
            .ok_or(Error::NotFound)
    }

    fn covering_start(
        &self,
        bible: BibleId,
        book: Book,
        (chapter, start): (u16, u16),
    ) -> Result<(u16, u16), Error> {
        let (covering, last): (Option<u16>, Option<u16>) = self.conn.query_row(
            "SELECT MAX(verse) FILTER (WHERE verse <= ?4), MAX(verse) FROM verses
             WHERE bible_id = ?1 AND book = ?2 AND chapter = ?3",
            (bible.0, book.number(), chapter, start),
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let is_inside = last.is_some_and(|last| start <= last.saturating_add(1));

        Ok((chapter, covering.filter(|_| is_inside).unwrap_or(start)))
    }

    fn covered_end(&self, bible: BibleId, passage: &Passage) -> Result<(u16, u16), Error> {
        let (chapter, end) = passage.reference().bounds().1;
        let next: Option<u16> = self.conn.query_row(
            "SELECT MIN(verse) FROM verses
             WHERE bible_id = ?1 AND book = ?2 AND chapter = ?3 AND verse > ?4",
            (bible.0, passage.reference().book().number(), chapter, end),
            |row| row.get(0),
        )?;

        Ok((chapter, next.map_or(u16::MAX, |next| next - 1)))
    }

    fn verses(
        &self,
        bible: BibleId,
        book: Book,
        ((chapter, start), (end_chapter, end)): ((u16, u16), (u16, u16)),
        limit: usize,
    ) -> Result<Vec<Verse>, Error> {
        let verses = self
            .conn
            .prepare_cached(
                "SELECT chapter, verse, text FROM verses
                 WHERE bible_id = ?1 AND book = ?2
                   AND (chapter, verse) >= (?3, ?4) AND (chapter, verse) <= (?5, ?6)
                 ORDER BY chapter, verse
                 LIMIT ?7",
            )?
            .query_map(
                (
                    bible.0,
                    book.number(),
                    chapter,
                    start,
                    end_chapter,
                    end,
                    i64::try_from(limit).unwrap_or(i64::MAX),
                ),
                |row| {
                    Ok(Verse {
                        chapter: row.get(0)?,
                        number: row.get(1)?,
                        text: row.get::<_, String>(2)?.into_boxed_str(),
                    })
                },
            )?
            .collect::<Result<_, _>>()?;

        Ok(verses)
    }

    fn last_verses(&self, bible: BibleId, reference: &Reference) -> Result<Vec<(u16, u16)>, Error> {
        let verses = self
            .conn
            .prepare_cached(
                "SELECT chapter, MAX(verse) FROM verses
                 WHERE bible_id = ?1 AND book = ?2 AND chapter BETWEEN ?3 AND ?4
                 GROUP BY chapter
                 ORDER BY chapter",
            )?
            .query_map(
                (
                    bible.0,
                    reference.book().number(),
                    reference.chapter(),
                    reference.end_chapter(),
                ),
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?
            .collect::<Result<_, _>>()?;

        Ok(verses)
    }

    pub fn search_verses(
        &self,
        bible: BibleId,
        query: &str,
        limit: usize,
    ) -> Result<Vec<VerseHit>, Error> {
        let Some(expression) = match_expression(query) else {
            return Ok(Vec::new());
        };
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);

        let mut statement = self.conn.prepare_cached(
            "SELECT verses.book, verses.chapter, verses.verse, verses.text
             FROM (SELECT rowid AS id, bm25(verses_fts) AS score
                   FROM verses_fts
                   WHERE verses_fts MATCH ?1
                     AND rowid BETWEEN ?2 << 40 AND ((?2 + 1) << 40) - 1
                   ORDER BY score, rowid
                   LIMIT ?3) AS hits
             JOIN verses
               ON verses.bible_id = ?2
              AND verses.book = (hits.id >> 32) & 255
              AND verses.chapter = (hits.id >> 16) & 65535
              AND verses.verse = hits.id & 65535
             ORDER BY hits.score, hits.id",
        )?;
        let mut rows = statement.query((expression, bible.0, limit))?;
        let mut hits = Vec::new();

        while let Some(row) = rows.next()? {
            let verse: u16 = row.get(2)?;
            let reference = Book::from_number(row.get(0)?)
                .and_then(|book| Reference::new(book, row.get(1).ok()?, Some((verse, verse))).ok());

            if let Some(reference) = reference {
                hits.push(VerseHit {
                    reference,
                    text: row.get::<_, String>(3)?.into_boxed_str(),
                });
            }
        }

        Ok(hits)
    }

    pub fn delete_bible(&mut self, id: BibleId) -> Result<(), Error> {
        self.conn
            .execute("DELETE FROM bibles WHERE id = ?1", [id.0])?;

        Ok(())
    }

    pub fn bible_index(&self, bible: BibleId) -> Result<Vec<BibleBook>, Error> {
        let mut statement = self.conn.prepare_cached(
            "SELECT book, chapter, MAX(verse) FROM verses
             WHERE bible_id = ?1
             GROUP BY book, chapter
             ORDER BY book, chapter",
        )?;
        let mut rows = statement.query([bible.0])?;
        let mut books: Vec<BibleBook> = Vec::new();

        while let Some(row) = rows.next()? {
            let number: u8 = row.get(0)?;
            let chapter: u16 = row.get(1)?;
            let max_verse: u16 = row.get(2)?;
            let Some(book) = Book::from_number(number) else {
                continue;
            };

            match books.last_mut() {
                Some(last) if last.book == book => last.chapters.push((chapter, max_verse)),
                _ => books.push(BibleBook {
                    book,
                    chapters: vec![(chapter, max_verse)],
                }),
            }
        }

        Ok(books)
    }
}

#[cfg(test)]
mod tests {
    use sdw_core::bible::Reference;

    use crate::{BibleId, Error, Library, ParallelMatch};

    const SAMPLE: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<!-- Synthetic Bible for tests -->
<XMLBIBLE biblename="Test Bible" type="x-bible">
  <INFORMATION><title>Informasi yang diabaikan</title></INFORMATION>
  <BIBLEBOOK bnumber="43" bname="Yohanes">
    <CHAPTER cnumber="3">
      <CAPTION>Judul perikop</CAPTION>
      <VERS vnumber="16">Karena <STYLE css="b">begitu</STYLE> besar<NOTE>catatan kaki</NOTE> kasih &amp; setia&#x21;</VERS>
      <VERS vnumber="17">Sebab
         Allah   mengutus<BR/>Anak-Nya</VERS>
      <VERS vnumber="18"/>
      <VERS vnumber="19">yang pertama</VERS>
      <VERS vnumber="19">duplikat</VERS>
      <VERS vnumber="20-21">ayat gabungan</VERS>
      <VERS vnumber="22">  </VERS>
    </CHAPTER>
  </BIBLEBOOK>
  <BIBLEBOOK bname="Kejadian">
    <CHAPTER cnumber="1"><VERS vnumber="1"><![CDATA[Pada mulanya]]></VERS></CHAPTER>
  </BIBLEBOOK>
  <BIBLEBOOK bnumber="70" bname="Tobit">
    <CHAPTER cnumber="1"><VERS vnumber="1">deuterokanonika</VERS></CHAPTER>
  </BIBLEBOOK>
</XMLBIBLE>"#;

    fn verse(library: &Library, book: u8, chapter: u16, verse: u16) -> Option<String> {
        library
            .conn
            .query_row(
                "SELECT text FROM verses WHERE book = ?1 AND chapter = ?2 AND verse = ?3",
                (book, chapter, verse),
                |row| row.get(0),
            )
            .ok()
    }

    fn verse_count(library: &Library) -> u32 {
        library
            .conn
            .query_row("SELECT count(*) FROM verses", [], |row| row.get(0))
            .unwrap()
    }

    #[test]
    fn import_counts_verses_and_skipped() {
        let mut library = Library::open_in_memory().unwrap();

        let report = library.import_zefania(SAMPLE.as_bytes(), "TST").unwrap();

        assert_eq!(report.verses, 5);
        assert_eq!(report.skipped, 3);
        assert_eq!(&*report.bible.title, "Test Bible");
        assert_eq!(library.bibles().unwrap(), vec![report.bible]);
    }

    #[test]
    fn verse_text_is_cleaned() {
        let mut library = Library::open_in_memory().unwrap();
        library.import_zefania(SAMPLE.as_bytes(), "TST").unwrap();

        assert_eq!(
            verse(&library, 43, 3, 16).as_deref(),
            Some("Karena begitu besar kasih & setia!")
        );
        assert_eq!(
            verse(&library, 43, 3, 17).as_deref(),
            Some("Sebab Allah mengutus Anak-Nya")
        );
        assert_eq!(verse(&library, 43, 3, 19).as_deref(), Some("yang pertama"));
        assert_eq!(verse(&library, 43, 3, 20).as_deref(), Some("ayat gabungan"));
        assert_eq!(verse(&library, 43, 3, 22), None);
    }

    #[test]
    fn book_without_number_is_recognized_by_name() {
        let mut library = Library::open_in_memory().unwrap();
        library.import_zefania(SAMPLE.as_bytes(), "TST").unwrap();

        assert_eq!(verse(&library, 1, 1, 1).as_deref(), Some("Pada mulanya"));
    }

    #[test]
    fn unknown_book_is_skipped_regardless_of_tag_spelling() {
        let lowercase = r#"<xmlbible><biblebook bnumber="70"><chapter cnumber="1">
            <vers vnumber="1">deuterokanonika</vers></chapter></biblebook>
            <biblebook bnumber="43"><chapter cnumber="3"><vers vnumber="16">one</vers>
            </chapter></biblebook></xmlbible>"#;
        let prefixed = r#"<zef:XMLBIBLE xmlns:zef="urn:zefania">
            <zef:BIBLEBOOK bnumber="70"><zef:CHAPTER cnumber="1"><zef:VERS vnumber="1">x</zef:VERS>
            </zef:CHAPTER></zef:BIBLEBOOK>
            <zef:BIBLEBOOK bnumber="43"><zef:CHAPTER cnumber="0"><zef:VERS vnumber="1">y</zef:VERS>
            </zef:CHAPTER><zef:CHAPTER cnumber="3"><zef:VERS vnumber="16">one</zef:VERS>
            </zef:CHAPTER></zef:BIBLEBOOK></zef:XMLBIBLE>"#;

        for (abbreviation, source) in [("LOWER", lowercase), ("PREFIX", prefixed)] {
            let mut library = Library::open_in_memory().unwrap();

            let report = library
                .import_zefania(source.as_bytes(), abbreviation)
                .unwrap();

            assert_eq!(report.verses, 1, "{abbreviation}");
            assert_eq!(verse(&library, 43, 3, 16).as_deref(), Some("one"));
        }
    }

    #[test]
    fn html_entities_are_decoded_and_unknown_ones_do_not_join_words() {
        let mut library = Library::open_in_memory().unwrap();
        let source = r#"<XMLBIBLE><BIBLEBOOK bnumber="43"><CHAPTER cnumber="3">
            <VERS vnumber="1">kasih&nbsp;setia</VERS>
            <VERS vnumber="2">Allah&mdash;Bapa &ldquo;kita&rdquo;&hellip;</VERS>
            <VERS vnumber="3">kasih&entitasasing;setia</VERS>
            </CHAPTER></BIBLEBOOK></XMLBIBLE>"#;

        library.import_zefania(source.as_bytes(), "TST").unwrap();

        assert_eq!(verse(&library, 43, 3, 1).as_deref(), Some("kasih setia"));
        assert_eq!(
            verse(&library, 43, 3, 2).as_deref(),
            Some("Allah\u{2014}Bapa \u{201c}kita\u{201d}\u{2026}")
        );
        assert_eq!(verse(&library, 43, 3, 3).as_deref(), Some("kasih setia"));
    }

    #[test]
    fn file_with_bom_is_still_read() {
        let mut library = Library::open_in_memory().unwrap();
        let source = format!("\u{feff}{SAMPLE}");

        assert!(library.import_zefania(source.as_bytes(), "TST").is_ok());
    }

    #[test]
    fn duplicate_abbreviation_is_rejected_case_insensitively() {
        let mut library = Library::open_in_memory().unwrap();
        library.import_zefania(SAMPLE.as_bytes(), "TST").unwrap();

        let result = library.import_zefania(SAMPLE.as_bytes(), " tst ");

        assert!(matches!(result, Err(Error::BibleExists(_))));
        assert_eq!(library.bibles().unwrap().len(), 1);
    }

    #[test]
    fn empty_abbreviation_is_rejected() {
        let mut library = Library::open_in_memory().unwrap();

        assert!(matches!(
            library.import_zefania(SAMPLE.as_bytes(), "  "),
            Err(Error::EmptyAbbreviation)
        ));
    }

    #[test]
    fn non_zefania_file_is_rejected_without_writing_anything() {
        let mut library = Library::open_in_memory().unwrap();

        for source in ["<html><body>not</body></html>", "plain text", ""] {
            assert!(
                matches!(
                    library.import_zefania(source.as_bytes(), "TST"),
                    Err(Error::NotZefania)
                ),
                "{source}"
            );
        }

        assert!(library.bibles().unwrap().is_empty());
    }

    #[test]
    fn broken_xml_aborts_whole_import() {
        let mut library = Library::open_in_memory().unwrap();
        let broken = r#"<XMLBIBLE><BIBLEBOOK bnumber="1"><CHAPTER cnumber="1">
            <VERS vnumber="1">one</VERS><VERS vnumber="2">two</CHAPTER></XMLBIBLE>"#;

        let result = library.import_zefania(broken.as_bytes(), "TST");

        assert!(matches!(result, Err(Error::Xml { .. })), "{result:?}");
        assert!(library.bibles().unwrap().is_empty());
        assert_eq!(verse_count(&library), 0);
    }

    #[test]
    fn file_without_verses_is_rejected() {
        let mut library = Library::open_in_memory().unwrap();
        let empty =
            r#"<XMLBIBLE biblename="Kosong"><BIBLEBOOK bnumber="1"></BIBLEBOOK></XMLBIBLE>"#;

        assert!(matches!(
            library.import_zefania(empty.as_bytes(), "TST"),
            Err(Error::EmptyBible)
        ));
        assert!(library.bibles().unwrap().is_empty());
    }

    #[test]
    fn non_utf8_file_is_rejected() {
        let mut library = Library::open_in_memory().unwrap();
        let latin1: &[u8] = b"<XMLBIBLE><BIBLEBOOK bnumber=\"1\"><CHAPTER cnumber=\"1\">\
            <VERS vnumber=\"1\">caf\xe9</VERS></CHAPTER></BIBLEBOOK></XMLBIBLE>";

        assert!(matches!(
            library.import_zefania(latin1, "TST"),
            Err(Error::Encoding)
        ));
    }

    #[test]
    fn deleting_translation_deletes_its_verses() {
        let mut library = Library::open_in_memory().unwrap();
        let report = library.import_zefania(SAMPLE.as_bytes(), "TST").unwrap();

        library.delete_bible(report.bible.id).unwrap();

        assert!(library.bibles().unwrap().is_empty());
        assert_eq!(verse_count(&library), 0);
    }

    #[test]
    fn translation_name_is_shown_with_abbreviation() {
        let mut library = Library::open_in_memory().unwrap();
        let report = library.import_zefania(SAMPLE.as_bytes(), "TST").unwrap();

        assert_eq!(report.bible.to_string(), "TST — Test Bible");
    }

    fn imported() -> (Library, BibleId) {
        let mut library = Library::open_in_memory().unwrap();
        let report = library.import_zefania(SAMPLE.as_bytes(), "TST").unwrap();

        (library, report.bible.id)
    }

    fn numbers(library: &Library, bible: BibleId, reference: &str) -> Vec<u16> {
        library
            .passage(bible, &Reference::parse(reference).unwrap())
            .unwrap()
            .verses()
            .iter()
            .map(|verse| verse.number)
            .collect()
    }

    #[test]
    fn whole_chapter_fetches_all_verses_in_order() {
        let (library, bible) = imported();

        assert_eq!(numbers(&library, bible, "Yoh 3"), [16, 17, 19, 20]);
    }

    #[test]
    fn range_fetches_only_verses_inside_it() {
        let (library, bible) = imported();

        assert_eq!(numbers(&library, bible, "Yoh 3:17-19"), [17, 19]);
        assert_eq!(numbers(&library, bible, "Yoh 3:16"), [16]);
    }

    #[test]
    fn range_is_narrowed_to_existing_verses() {
        let (library, bible) = imported();

        let passage = library
            .passage(bible, &Reference::parse("Yoh 3:1-40").unwrap())
            .unwrap();

        assert_eq!(passage.reference().to_string(), "Yohanes 3:16-20");
        assert_eq!(passage.translation(), "TST");
    }

    fn with_chapters(sizes: &[u16]) -> (Library, BibleId) {
        let chapters: String = (1..)
            .zip(sizes)
            .map(|(chapter, &size)| {
                let verses: String = (1..=size)
                    .map(|verse| format!(r#"<VERS vnumber="{verse}">{chapter}:{verse}</VERS>"#))
                    .collect();
                format!(r#"<CHAPTER cnumber="{chapter}">{verses}</CHAPTER>"#)
            })
            .collect();
        let source =
            format!(r#"<XMLBIBLE><BIBLEBOOK bnumber="1">{chapters}</BIBLEBOOK></XMLBIBLE>"#);
        let mut library = Library::open_in_memory().unwrap();
        let report = library.import_zefania(source.as_bytes(), "TST").unwrap();

        (library, report.bible.id)
    }

    #[test]
    fn range_across_chapters_is_fetched_in_reading_order() {
        let (library, bible) = with_chapters(&[4, 2, 5]);
        let cases = [
            ("Kej 1:3-3:1", "1:3 1:4 2:1 2:2 3:1", "Kejadian 1:3-3:1"),
            ("Kej 1-2", "1:1 1:2 1:3 1:4 2:1 2:2", "Kejadian 1-2"),
            ("Kej 2:2-9:9", "2:2 3:1 3:2 3:3 3:4 3:5", "Kejadian 2:2-3:5"),
        ];

        for (input, expected, narrowed) in cases {
            let passage = library
                .passage(bible, &Reference::parse(input).unwrap())
                .unwrap();
            let texts: Vec<&str> = passage.verses().iter().map(|verse| &*verse.text).collect();

            assert_eq!(texts.join(" "), expected, "{input}");
            assert_eq!(passage.reference().to_string(), narrowed, "{input}");
        }
    }

    fn import(library: &mut Library, abbreviation: &str, verses: &[u16]) -> BibleId {
        let verses: String = verses
            .iter()
            .map(|verse| format!(r#"<VERS vnumber="{verse}">{abbreviation}{verse}</VERS>"#))
            .collect();
        let source = format!(
            r#"<XMLBIBLE><BIBLEBOOK bnumber="19"><CHAPTER cnumber="3">{verses}</CHAPTER></BIBLEBOOK></XMLBIBLE>"#
        );

        library
            .import_zefania(source.as_bytes(), abbreviation)
            .unwrap()
            .bible
            .id
    }

    #[test]
    fn second_translation_is_paired_and_checked_for_numbering() {
        let mut library = Library::open_in_memory().unwrap();
        let first = import(&mut library, "TB", &[1, 2, 3]);
        let same = import(&mut library, "BIS", &[1, 2, 3]);
        let shifted = import(&mut library, "NIV", &[1, 2]);
        let other = import(&mut library, "KJV", &[3]);
        let reference = Reference::parse("Mzm 3:1-2").unwrap();
        let cases = [
            (same, "TB / BIS", ParallelMatch::Aligned),
            (shifted, "TB / NIV", ParallelMatch::NumberingDiffers),
            (other, "TB", ParallelMatch::Missing),
        ];

        for (parallel, translations, expected) in cases {
            let (passage, found) = library
                .passage_with_parallel(first, Some(parallel), &reference)
                .unwrap();

            assert_eq!(passage.translations(), translations);
            assert_eq!(found, expected, "{translations}");
            assert_eq!(passage.verses().len(), 2);
        }
    }

    fn paired(first: &[u16], second: &[u16], reference: &str) -> (Vec<u16>, ParallelMatch) {
        let mut library = Library::open_in_memory().unwrap();
        let first = import(&mut library, "TB", first);
        let second = import(&mut library, "BIS", second);
        let (passage, found) = library
            .passage_with_parallel(first, Some(second), &Reference::parse(reference).unwrap())
            .unwrap();
        let numbers = passage.parallel().map_or_else(Vec::new, |parallel| {
            parallel.verses().iter().map(|verse| verse.number).collect()
        });

        (numbers, found)
    }

    #[test]
    fn merged_verses_at_the_range_edges_keep_their_second_translation() {
        use ParallelMatch::{Aligned, Missing, NumberingDiffers};

        let full = [19, 20, 21, 22];
        let merged = [19, 20, 22];

        assert_eq!(
            paired(&full, &merged, "Mzm 3:21"),
            (vec![20], NumberingDiffers)
        );
        assert_eq!(
            paired(&full, &merged, "Mzm 3:21-22"),
            (vec![20, 22], NumberingDiffers)
        );
        assert_eq!(paired(&merged, &full, "Mzm 3:20"), (vec![20, 21], Aligned));
        assert_eq!(paired(&full, &full, "Mzm 3:20"), (vec![20], Aligned));
        assert_eq!(
            paired(&full, &[19, 20, 21], "Mzm 3:22"),
            (vec![21], NumberingDiffers)
        );
        assert_eq!(paired(&full, &[1, 2], "Mzm 3:20"), (vec![], Missing));
    }

    #[test]
    fn a_longer_second_translation_does_not_block_the_passage() {
        let limit = super::PASSAGE_LIMIT as u16;
        let first: Vec<u16> = (1..=limit).collect();
        let second: Vec<u16> = (1..=limit + 1).collect();

        let (numbers, found) = paired(&first, &second, "Mzm 3");

        assert_eq!(numbers, second);
        assert_eq!(found, ParallelMatch::NumberingDiffers);
    }

    #[test]
    fn passage_longer_than_the_limit_is_rejected() {
        let limit = super::PASSAGE_LIMIT as u16;
        let (library, bible) = with_chapters(&[limit, 1]);

        assert_eq!(
            numbers(&library, bible, "Kej 1").len(),
            super::PASSAGE_LIMIT
        );
        assert!(matches!(
            library.passage(bible, &Reference::parse("Kej 1-2").unwrap()),
            Err(Error::PassageTooLong { limit: 500 })
        ));
    }

    const SEARCHABLE: &str = r#"<XMLBIBLE>
        <BIBLEBOOK bnumber="45"><CHAPTER cnumber="3">
            <VERS vnumber="23">Karena semua orang telah berbuat dosa</VERS>
            <VERS vnumber="24">dan oleh kasih karunia telah dibenarkan dengan cuma-cuma</VERS>
        </CHAPTER></BIBLEBOOK>
        <BIBLEBOOK bnumber="49"><CHAPTER cnumber="2">
            <VERS vnumber="8">Sebab karena kasih karunia kamu diselamatkan oleh iman</VERS>
        </CHAPTER></BIBLEBOOK></XMLBIBLE>"#;

    fn hits(library: &Library, bible: BibleId, query: &str) -> Vec<String> {
        let mut hits: Vec<String> = library
            .search_verses(bible, query, 100)
            .unwrap()
            .iter()
            .map(|hit| hit.reference.to_string())
            .collect();
        hits.sort();
        hits
    }

    #[test]
    fn verse_text_search_matches_every_word_by_prefix() {
        let mut library = Library::open_in_memory().unwrap();
        let bible = library
            .import_zefania(SEARCHABLE.as_bytes(), "TB")
            .unwrap()
            .bible
            .id;

        assert_eq!(
            hits(&library, bible, "kasih karunia"),
            ["Efesus 2:8", "Roma 3:24"]
        );
        assert_eq!(hits(&library, bible, "KASIH selamat"), [""; 0]);
        assert_eq!(hits(&library, bible, "KARUNIA disela"), ["Efesus 2:8"]);
        assert_eq!(hits(&library, bible, "\"cuma-cuma\""), ["Roma 3:24"]);
        assert_eq!(library.search_verses(bible, "kasih", 1).unwrap().len(), 1);
        assert_eq!(
            &*library.search_verses(bible, "iman", 1).unwrap()[0].text,
            "Sebab karena kasih karunia kamu diselamatkan oleh iman"
        );
    }

    #[test]
    fn verse_search_accepts_any_input() {
        let (library, bible) = imported();

        for query in ["", "  ", "\"", "*", "AND OR NOT", "text:kasih", "(", "-"] {
            assert!(library.search_verses(bible, query, 10).is_ok(), "{query}");
        }
    }

    #[test]
    fn verse_search_stays_inside_the_selected_translation() {
        let (mut library, first) = imported();
        let second = library
            .import_zefania(SEARCHABLE.as_bytes(), "OTHER")
            .unwrap()
            .bible
            .id;

        assert_eq!(hits(&library, first, "kasih"), ["Yohanes 3:16"]);
        assert_eq!(hits(&library, second, "kasih"), ["Efesus 2:8", "Roma 3:24"]);
    }

    #[test]
    fn deleting_a_translation_clears_its_search_index() {
        let (mut library, first) = imported();
        library.delete_bible(first).unwrap();
        let second = library
            .import_zefania(SEARCHABLE.as_bytes(), "TB")
            .unwrap()
            .bible
            .id;
        let indexed: u32 = library
            .conn
            .query_row(
                "SELECT count(*) FROM verses_fts WHERE verses_fts MATCH 'allah OR kasih'",
                [],
                |row| row.get(0),
            )
            .unwrap();

        assert_eq!(first, second);
        assert_eq!(indexed, 2);
        assert_eq!(hits(&library, second, "allah"), [""; 0]);
    }

    #[test]
    fn missing_verses_are_not_found() {
        let (library, bible) = imported();

        for reference in ["Yoh 3:40-50", "Yoh 4", "Why 1"] {
            assert!(
                matches!(
                    library.passage(bible, &Reference::parse(reference).unwrap()),
                    Err(Error::NotFound)
                ),
                "{reference}"
            );
        }
    }

    #[test]
    fn deleted_translation_is_not_found() {
        let (mut library, bible) = imported();
        library.delete_bible(bible).unwrap();

        assert!(matches!(
            library.passage(bible, &Reference::parse("Yoh 3").unwrap()),
            Err(Error::NotFound)
        ));
    }

    #[test]
    fn passage_comes_from_selected_translation() {
        let (mut library, first) = imported();
        let other = r#"<XMLBIBLE><BIBLEBOOK bnumber="43"><CHAPTER cnumber="3">
            <VERS vnumber="16">other version</VERS></CHAPTER></BIBLEBOOK></XMLBIBLE>"#;
        let second = library
            .import_zefania(other.as_bytes(), "OTHER")
            .unwrap()
            .bible
            .id;
        let reference = Reference::parse("Yoh 3:16").unwrap();

        let first = library.passage(first, &reference).unwrap();
        let second = library.passage(second, &reference).unwrap();

        assert_eq!(
            &*first.verses()[0].text,
            "Karena begitu besar kasih & setia!"
        );
        assert_eq!(&*second.verses()[0].text, "other version");
        assert_eq!(second.translation(), "OTHER");
    }

    #[test]
    fn bible_index_lists_books_chapters_and_max_verses() {
        let (library, bible) = imported();

        let index = library.bible_index(bible).unwrap();

        assert_eq!(index.len(), 2);
        assert_eq!(
            index[0].book,
            sdw_core::bible::Book::from_number(1).unwrap()
        );
        assert_eq!(index[0].chapters, vec![(1, 1)]);
        assert_eq!(
            index[1].book,
            sdw_core::bible::Book::from_number(43).unwrap()
        );
        assert_eq!(index[1].chapters, vec![(3, 20)]);
    }
}
