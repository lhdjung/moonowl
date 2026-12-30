# How Moonowl compares, and whether it can find readers

Asked on 30 December 2026: how does Moonowl compare to the other PDF
software out there, and how much potential does it have to make a splash and
get traction? One condition is fixed: Moonowl stays free and open source
forever.

**Answer: as a reader, Moonowl is good enough to be somebody's favourite. A
big splash is unlikely, and a loyal following among people who read papers is
realistic.** The app is not what holds it back. Today nobody can find it, the
public download is three weeks old, and both macOS and Windows warn against
opening it. The autumn of 2026 also brought several free PDF programs written
in Rust, so "free, open source, no account, written in Rust" no longer sets
anything apart. What does is the reading itself (pages in the theme's
colours, Reflow, support for LaTeX) and the comparison of two versions, which
is the best reason for an academic to try Moonowl the first time.

**Status, 30 December 2026.** The part on comparing two versions was added
later the same day, after trying it on published papers. Some points were
fixed then as well; they are marked *done*. The new nightly build and the
website went online that evening, so what is said about them above and in the
tables is how it was before.

All numbers were collected on 30 December 2026. What the rivals can do is
taken from their own READMEs and websites. None of them was installed or
tested for this.

## Where Moonowl stands today

- The repository has been public since August and has 0 stars, 0 forks and 0
  issues. GitHub counted no visits in the last 14 days, and the current
  download files have been fetched 13 times in all.
- There is no numbered release. The only download is the nightly build of 7
  December. `dev` is 280 commits ahead of `main`, so Reflow, built on 24
  December, is not in any download.

So nothing is known yet about whether people like it. Nobody has turned it
down, because nobody has seen it.

## The other programs

| Program | Stars | Platforms | Licence | What it is |
|---|---|---|---|---|
| Stirling-PDF | 100,302 | desktop, web, self-hosted | open core | a toolbox for editing and converting |
| **PdfCraft** | 24,992 | macOS, Windows, Linux, web | MIT or Apache | reader and editor in Rust, since September 2026 |
| SumatraPDF | 18,411 | Windows | GPL | small and fast reader |
| Zotero | 16,351 | all, and mobile | AGPL | reference manager with a good reader |
| Sioyek | 10,117 | macOS, Windows, Linux | GPL | reader for papers; last stable release in 2022 |
| **KillerPDF** | 4,812 | Windows, Linux, Android | GPL | editor, since April 2026 |
| **Darkline** | 2,197 | macOS, Windows, Linux, web | MIT or Apache | reader and editor in Rust, since December 2026 |
| Okular | (KDE) | Linux, Windows, macOS | GPL | the broadest open source viewer |
| Skim | (SourceForge) | macOS | BSD | reader for papers and LaTeX |
| **Kitab** | 366 | Windows first | AGPL | reader for many formats in Rust, since November 2026 |
| **Lampka** | closed | Windows | paid Pro, £29 | reader for papers and theses |

Acrobat, Preview, and the viewers in Edge, Chrome and Firefox are what most
people use, because they are already there. Moonowl will not replace them for
someone who opens a PDF twice a week.

The programs in bold are new, and they change the picture:

- **PdfCraft** has Moonowl's licence, language and platforms. It has forms,
  text recognition, redaction, comments and a command-line tool, and its
  downloads are signed. Its latest stable release counts about 1.4 million
  downloads over all files, a number that includes automatic ones.
- **Darkline** comes from the makers of OpenCode (237,874 stars). It edits
  the text of a PDF, signs with certificates, follows SyncTeX both ways and
  has dark pages.
- **Lampka** is the closest in spirit: long documents, dark pages that keep
  charts in colour, a reading ruler. It charges for link previews, reading
  aloud, and saving highlights into the PDF. Moonowl gives all three away, on
  three platforms.

## What Moonowl does better

No single feature is unique. The combination is, as far as I could find:

1. **Pages in the theme's colours.** Moonowl has 21 themes that colour the
   page and the interface alike, and coloured text and charts keep their hue.
   PdfCraft's README lists a light and a dark theme, Kitab has ten themes,
   KillerPDF 14. People ask for this: Zotero's forum has several threads
   about dark mode spoiling pictures, and Zotero 8 changed its behaviour.
2. **Reflow with the marks kept.** The document becomes one column in the
   reader's own font, and highlights made there are written into the PDF.
   None of the READMEs of PdfCraft, Darkline, KillerPDF and Kitab mentions
   anything like it for PDFs. It is also the youngest feature, with known
   faults in newspaper columns.
3. **Restraint.** PdfCraft and Darkline are editors that also read. Moonowl
   is a reader, and its tools stay out of sight until they are wanted.
4. **LaTeX.** Reloading without losing the place, and SyncTeX both ways, on
   all three platforms. Skim is only for macOS, SumatraPDF only for Windows.
5. **Comparing versions of a paper.** See the next section.
6. **Care for the file.** Marks are standard annotations, signed documents
   keep their signatures, redaction removes the words, and every write has
   undo. This earns trust, but it does not attract anybody by itself.

## Comparing a manuscript with the proofs

After acceptance, a journal edits a paper, sets it in its own layout and gives
the authors a few days to check the proofs. Often nothing says what was
changed. Academics meet this with every paper they publish, and co-authors and
reviewers have a similar problem with each revision.

**Moonowl's comparison is made for this.** It compares words and not layout.
Line breaks, running heads, page numbers, the line numbers of a manuscript,
footnotes on another page and the journal's margin on the first page do not
count as changes. The report shows the pages side by side and lists every
difference with its page, so it can be sent to a co-author or the publisher.
Nothing is uploaded, which matters for a paper that is not published yet.

**What others offer.** This was looked up, not tested:

- Acrobat compares files in its Pro version, which is paid.
- diff-pdf (4,384 stars, free) lays the pages over each other. That works when
  the layout is the same, and fails when a journal has set the paper anew.
- Darkline compares words, moved paragraphs, form values and pixels, and
  KillerPDF shows two versions side by side. Both are free, so a comparison
  alone is not unique. Darkline's page about it speaks of revised drawings,
  and neither program mentions manuscripts and proofs.
- PdfCraft's and Kitab's READMEs mention no comparison.

**People want it.** On Hacker News, diff-pdf got 589 points in 2024 and a
similar tool 169 in 2022. No PDF reader did as well there in 2026: the best
got 179.

**How well it works.** Three papers from arXiv were compared with their
versions in PLOS ONE. Each comparison took about two seconds.

- One manuscript was dated three weeks before publication, so what differs is
  the journal's work. The report shows it clearly: "USA" became "United States
  of America", an "etc." was added, a citation was added and the later ones
  were renumbered, and "Eqs." lost its full stop.
- **Formulas are the weak point.** The report listed 333 differences, and 130
  of them are in formulas where the journal's font does not say which
  character each sign is, so that "=" is read as "¼". On the pages looked at,
  those formulas are the same in both files. The real changes are hard to
  find among them.
- In a paper with fewer formulas, 51 of 548 were of this kind, and in the
  third there were none. Both had been revised before they were published, so
  the many changes of wording listed there are real.
- **The reference list takes up a large part of the report.** Journals restyle
  every reference, and in the second paper about half of the 548 differences
  are on the pages with the references: commas, initials, "doi:" made into a
  link. They are real, but nobody wants to go through them one by one.
- "Δ" in running text was marked each time, because the manuscript and the
  journal use two different characters for it. *Done:* they are now the same,
  in Find too.

So the feature looks ready for papers with few formulas, and not yet for
mathematics, physics or statistics. All three manuscripts were made with
LaTeX, so one from Word should be tried as well. Two improvements would help
most:

1. A formula whose letters cannot be trusted is counted as one item, "formula,
   please check", or the two are compared by how they look.
2. The differences in the reference list are a part of their own in the list
   and in the sidebar, after those in the text.

**What it means for the announcement.** This brings people in, and the reading
keeps them. A new reader has to be better than a habit, but nobody has a habit
for checking proofs. It also gives a clear story: "The journal changed my
paper and did not say where." It suits places where another PDF reader would
be ignored, such as mailing lists of a field, university libraries, and blogs
about academic writing. The limit is how often it is needed, a few times a
year, so it can start the use of Moonowl but not sustain it.

## Where it is behind

- **It cannot change a page's text or sign with a certificate.** Darkline and
  KillerPDF do both. The roadmap rules out the first for good reasons.
- **It is in English only.** Kitab has 12 languages, KillerPDF 28.
- **Windows is hardly tested.** Printing, text recognition and reading aloud
  have never run on a real Windows computer, and Windows is the largest
  desktop platform.
- **It is one person's project.** So are some of the others, but a reader who
  depends on it will ask what happens if that person stops.
- **"Fast and lean" is a claim without a comparison.** Kitab publishes
  benchmarks against SumatraPDF. Moonowl has `scripts/time-to-page.sh` and no
  published numbers.

## What gets a PDF program noticed

**The usual result is silence.** GitHub finds 8,919 repositories created in
2026 that match "pdf reader". Of these, 170 have ten stars or more, 29 have a
hundred, and 5 have a thousand. Many are exercises, so Moonowl's chances are
better than that. On Hacker News, 58 "Show HN" posts in 2026 had a title about
a PDF reader, viewer or editor. The median got 3 points, and 4 got 50 or more.

**Being good is not enough, and an audience helps most.** Darkline's post on
Hacker News got 2 points, yet it had 2,197 stars within a month, because its
makers already had followers. PdfCraft never got more than 11 points there. It
belongs to a family of about twenty apps with a community of their own. I
could not find out where most of its stars came from.

**A clear audience or a story works without followers:**

- Sioyek, "for reading research papers", got 272, 238 and 336 points in three
  separate years. This is the best model for Moonowl.
- Veil, a web page that only makes PDFs dark without spoiling the pictures,
  got 100 points in March 2026, and a PhD student wrote that they were "the
  exact target market". That is Moonowl's first strength as a whole product.
- Pryzmera got 179 points in December 2026, although it is closed and costs
  $60. Its author told how his father could not open his CAD drawings, and
  gave one measured claim.

Luck still matters. Lampka made nearly the same promise as Veil and got 9.

**Even success is modest in size.** Sioyek, after five years and 10,000 stars,
is installed from Flathub about 590 times a month, and Okular about 14,600
times. Skim is installed through Homebrew about 17,000 times a year.

## How likely is it?

These are my estimates for the first year, assuming the obstacles below are
removed and Moonowl is properly announced. They are judgement, not
calculation.

| Outcome | Chance |
|---|---|
| A splash: thousands of stars, press, a name people know | about 5% |
| A following: several hundred stars, regular users, bug reports from strangers | about 30% |
| A few dozen users who like it | about 45% |
| Hardly any notice | about 20% |

Without a release, signing and an announcement, the last row is close to
certain.

## What stands in the way

In the order they matter:

1. **There is no release.** The release workflow needs `main` to pass its
   checks, and CI has failed on every run on `dev` since 25 December, each
   time over the same clippy lint in `core/src/blocks.rs`. It went unnoticed
   because CI uses Rust 1.98.1, and the newer Rust on the Mac no longer
   reports it. *Done:* the loop is rewritten, CI passes on all three systems,
   and a new nightly build came out on 30 December. A numbered release is
   still missing.
2. **The website is not online.** `https://lhdjung.github.io/moonowl` answers
   404, because GitHub Pages was not turned on for the repository, and `main`
   does not have the website yet. The repository names no homepage either.
   *Done:* the website is online, and its download links work. The
   repository still names no homepage.
3. **The downloads are not signed.** Many people stop at such a warning, and
   it closes channels too. Homebrew disabled Sioyek's cask because it fails
   the Gatekeeper check: it had 2,466 installs in the past year and none in
   the last 30 days.
   - *macOS:* an Apple developer account, $99 a year. Nothing else will do.
   - *Windows:* the Microsoft Store signs MSIX packages for free, and
     registering as an individual is free. Microsoft's paid signing service
     takes individuals only from the USA and Canada. SignPath signs open
     source projects for free, but wants a released project with some
     reputation. It excludes *commercial* dual licensing, which "MIT or
     Apache" is not.
4. **The code was written by an AI, and some places turn that away.** The
   README says so openly, which is right and should stay. But:
   - Reddit's r/opensource has banned AI-built projects since October 2026,
     and it no longer wants common student projects either, for which PDF viewers
     are named as an example. It also asks for a year of maintenance and
     several contributors.
   - Flathub requires AI-generated code to be disclosed, and a reviewer may
     refuse the app because of it. The Flathub manifest and the pull request
     must not be written by an AI.
   - Hacker News allows such projects but not "quickly-generated one-offs",
     and no generated or AI-edited text in posts. **The announcement and the
     answers have to be written by you.** New accounts are reported to be
     barred from posting a Show HN, so check yours early.
5. **The README says what every rival says.** Free, open source, no paywall
   and Rust are all in PdfCraft's and Darkline's first lines too. *Done:* it
   now begins with what sets Moonowl apart.

## What I would do

1. **Release 0.1.0**, with CI repaired, `dev` merged, and the website online.
2. **Pay for the Apple account** and sign the macOS build. This is the best
   use of $99 in the whole project.
3. **Print, recognise text and read aloud once on a real Windows computer**,
   then publish through the Microsoft Store. Until then, call Windows a
   preview.
4. **Say one thing first.** For example: "A calm PDF reader for people who
   read papers for hours. The page takes your colours, and the figures keep
   theirs." Show it in a short recording: a paper with a coloured chart
   changes theme, then turns into one column. Free and open source comes
   second, as the reason to trust it. For academics, begin with the proofs
   instead, and show a report made from a real paper.
5. **Ask ten people who read papers to use it for a week** before announcing
   it. Moonowl has had no outside users, and the first hundred strangers
   should not be the ones to find the obvious faults.
6. **Announce it to small groups that already want it**, then to everyone:
   people who write LaTeX and Typst; the communities around Catppuccin, Rosé
   Pine, Dracula and Nord, whose palettes Moonowl ships; academics who are
   checking proofs; and then a Show HN that tells why you built it. Read each place's rules on AI first.
7. **Get into the package managers.** Homebrew wants 75 stars, or 225 if the
   author submits it, and a signed app. winget comes once the Windows build is
   signed.
8. **Publish one honest measurement**, such as the time to the first page and
   the memory in use, against Preview, SumatraPDF, Okular and PdfCraft,
   including where Moonowl loses.

New features are not on this list on purpose. Moonowl already does more than
its announcement can mention, and PdfCraft and Darkline will win any race for
the longest list. Editing text, EPUB and an AI assistant would each make it
more like the others. If anything is built before the release, it should be
making two things dependable that the new rivals do not advertise: Reflow, and
the comparison of a manuscript with its proofs.

## Free forever

This does not limit Moonowl's chances. Its audience prefers it, and the
strongest rivals are free as well, so a price would only hurt. Three things
follow from it:

- **The costs are small**: $99 a year for Apple, and perhaps a domain.
  Donations would not break the promise, as long as nothing depends on them.
- **The promise holds for the code, not for copies.** MIT and Apache let
  anyone sell a closed version. Only a licence such as the GPL prevents that.
  I would keep the present licence: it helps contributors, and a closed copy
  takes nothing away from the readers of the free one.
- **Time is the real cost.** If it does find users, it brings support
  requests and no income. Say in the README what people can expect, for
  example that bugs are fixed and most feature requests are declined.

## How to tell whether it works

Three months after the announcement, look at these:

- **Bug reports from strangers.** Ten people who care enough to write mean
  more than two hundred stars.
- **75 stars**, which opens Homebrew.
- **Downloads of the second release.** They show who came back.

If all three stay near zero after two honest attempts in different places, the
market has answered. Moonowl would still be what it was built to be, a reader
its author likes to use, and that needs no traction.

## Sources

- Stars, dates and downloads: the GitHub API. Installs: formulae.brew.sh and
  Flathub's statistics. Homebrew counts only users who allow it.
- The papers compared: arXiv 2308.05006, 2210.00905 and 2310.04797, with
  PLOS ONE e0297862, e0284212 and e0315017.
- Points on Hacker News: hn.algolia.com. The 58 posts include a few that are
  not readers, such as résumé editors.
- Features: the READMEs of [PdfCraft](https://github.com/storytold/pdfcraft),
  [Darkline](https://github.com/anomalyco/darkline),
  [KillerPDF](https://github.com/SteveTheKiller/KillerPDF) and
  [Kitab](https://github.com/t21dev/kitab), and
  [Lampka's website](https://lampka.app/),
  [Darkline on comparing](https://anoma.ly/darkline/compare-pdf/) and
  [Adobe on comparing files](https://helpx.adobe.com/acrobat/using/compare-documents.html).
  A feature that is not mentioned there may still exist. What is said about SumatraPDF, Skim and Okular is
  partly general knowledge.
- Rules: Homebrew's
  [notability thresholds](https://docs.brew.sh/Package-Acceptance-Policy) and
  [cask rules](https://docs.brew.sh/Acceptable-Casks),
  [Flathub's requirements](https://docs.flathub.org/docs/for-app-authors/requirements),
  [Show HN](https://news.ycombinator.com/showhn.html),
  [SignPath's terms](https://signpath.org/terms),
  [Microsoft on code signing](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/code-signing-options).
  The bar on new accounts at Hacker News is reported by launch guides, not by
  its own page.
- r/opensource:
  [Tom's Hardware](https://www.tomshardware.com/tech-industry/artificial-intelligence/reddits-r-opensource-bans-ai-made-and-ai-focused-projects-also-bans-non-english-speakers-sweeping-new-rules-spark-backlash-over-linux-kernel-contributions-and-solo-developers)
  and [PPC Land](https://ppc.land/r-opensource-bans-ai-built-projects-for-its-98-000-weekly-visitors/).
- Zotero's dark mode:
  [forum thread](https://forums.zotero.org/discussion/112344/pdf-reader-dark-mode-should-have-an-option-to-keep-the-images-as-is-not-making-it-negative).
