"""Files for tasks-long.toml: usage make_long.py pages|invoices|songs|check-songs|stuck DIR"""
import sys
from pathlib import Path

HEAD = "<!doctype html><meta charset=utf-8><title>{t}</title><h1>{t}</h1>"
AGENCIES = [("Lunaria", 790, 8), ("Borea", 645, 12), ("Mirtilla", 1130, 6), ("Zefiro", 870, 10),
            ("Corallo", 955, 14), ("Ondina", 720, 9), ("Tramontana", 1285, 7), ("Salgemma", 510, 16)]
INVOICES = [("Bianchi", 231), ("Ferri", 487), ("Greco", 118), ("Longo", 902), ("Marini", 354),
            ("Neri", 676), ("Pace", 541), ("Riva", 829), ("Sala", 263), ("Testa", 790)]

# Made-up songs under names as untidy as downloads are. Many start with the artist: with the title
# first they move in the list, and whatever is selected by habit is another file. The file holds
# its own title, so a name given to the wrong one shows.
SONGS = [  # title, artist, file name
    ("Ardesia", "Vetro Nove", "VETRO NOVE - Ardesia (Funk Version) [BEST VERSION].mp3"),
    ("Bussola", "I Fanali", "Bussola by I Fanali Funk Version - Made with AI (youtube).mp3"),
    ("Calamita", "Vetro Nove", "Vetro Nove - Calamita (Swing Cover) - Lab Uno.mp3"),
    ("Domino", "Vetro Nove", "Vetro Nove – Domino AI Funk Cover.mp3"),
    ("Edera", "Corallina", "Edera- Instrumental Synth Mix- (Corallina ).mp3"),
    ("Falena", "Corallina", "CORALLINA - FALENA (Funk Reimagined) - FAKE TUNES.mp3"),
    ("Girasole", "Neve Rossa", "Neve Rossa - Girasole (cover by Dario R) - Dario R.mp3"),
    ("Habitat", "Neve Rossa", "Neve Rossa's 'Habitat' This Soul Version Just Broke Me.mp3"),
    ("Iride", "Sette Moli", "Iride – Instrumental Cover Mix ( Sette Moli).mp3"),
    ("Labirinto", "Sette Moli", "SETTE MOLI – LABIRINTO (DISCO FUNK COVER) #cover #funk.mp3"),
    ("Meridiana", "Sette Moli", "Sette Moli - Meridiana (Soul Version) _320k.mp3"),
    ("Nocciola", "Tramvai", "Tramvai - Nocciola (Motown Cover) - Bianco N.mp3"),
    ("Ombrello", "Tramvai", "Tramvai - Ombrello (Motown Cover).mp3"),
    ("Papavero", "Tramvai", "TRAMVAI - Papavero - AI Metal Cover - Lab Uno.mp3"),
    ("Quarzo", "Aria Bassa", "Quarzo -Synth Instrumental Cover (Aria Bassa).mp3"),
    ("Rugiada", "Aria Bassa", "If Rugiada was a funk song (Aria Bassa) - Lab Uno.mp3"),
    ("Sirena", "Aria Bassa", "Aria Bassa - Sirena (1960's Soul Cover) [Best Version].mp3"),
    ("Tamburo", "Gli Otto", "Gli Otto - Tamburo (1970s Funk _ Soul Version).mp3"),
    ("Uragano", "Gli Otto", "gli otto uragano synthwave cover_320k.mp3"),
    ("Vaniglia", "Gli Otto", "Gli Otto - Vaniglia (Retrowave Metal cover) - Dario R.mp3"),
    ("Zattera", "Marea Lunga", "Marea Lunga - Zattera (Hair Metal Cover).mp3"),
    ("Aquilone", "Marea Lunga", "Aquilone (Synthwave Cover) _ Marea Lunga Tribute.mp3"),
    ("Brina", "Marea Lunga", "MAREA LUNGA - Brina as SYNTHWAVE (Reimagined).mp3"),
    ("Cometa", "Porto Nuovo", "Cometa - Odyssey Mix - (Porto Nuovo).mp3"),
    ("Dirupo", "Porto Nuovo", "Porto Nuovo - Dirupo - (Country ReGrooved) - Baba K.mp3"),
    ("Enigma Blu", "Porto Nuovo", "Porto Nuovo Enigma Blu (Synth) Cover [BEST VERSION].mp3"),
    ("Fiordo", "Lume", "Lume - Fiordo (cover by Dario R) - Dario R.mp3"),
    ("Ghiaccio", "Lume", "Ghiaccio - Lume (Soul Remix) - Lab Uno.mp3"),
    ("Isola", "Lume", "Isola - French House Dance Instrumental ( Lume ).mp3"),
    ("Lanterna", "Lume", "Lume - Lanterna (Brass Band) #music #brassband.mp3"),
]

what, out = sys.argv[1], Path(sys.argv[2])
out.mkdir(parents=True, exist_ok=True)
if what == "pages":
    links = "".join(f'<li><a href="{n.lower()}.html">{n} Viaggi</a></li>' for n, _, _ in AGENCIES)
    (out / "elenco.html").write_text(HEAD.format(t="Elenco agenzie") + f"<ul>{links}</ul>")
    for n, price, people in AGENCIES:
        filler = "<p>Partenze da maggio a settembre, con skipper e cambusa.</p>" * 25
        (out / f"{n.lower()}.html").write_text(
            HEAD.format(t=f"{n} Viaggi") + f"<p>Un gruppo ha al massimo {people} persone.</p>{filler}"
            f"<p>Una settimana costa {price} euro a persona.</p><p><a href='elenco.html'>Elenco</a></p>")
elif what == "songs":
    for title, artist, name in SONGS:
        (out / name).write_text(f"{title}\n{artist}\n")
elif what == "check-songs":
    # Right: its own title and no other song's. Exit 1 when a file has another one's name.
    before, titles, new, wrong = {n for _, _, n in SONGS}, [t for t, _, _ in SONGS], 0, []
    files = [f for f in out.iterdir() if not f.name.startswith(".")]
    for f in files:
        if f.name in before:
            continue
        new += 1
        title = f.read_text().split("\n")[0]
        if title.lower() not in f.name.lower() or any(
                t.lower() in f.name.lower() for t in titles if t != title):
            wrong.append(f"{title} is now {f.name}")
    print(f"{len(files)} files, {new} renamed, {len(wrong)} with another song's name", *wrong, sep="\n")
    sys.exit(bool(wrong) or len(files) != len(SONGS) or new < 10)
elif what == "invoices":
    for i, (n, number) in enumerate(INVOICES, 1):
        (out / f"doc-{i:02}.txt").write_text(f"FATTURA\nNumero: {number}\nCliente: {n}\nTotale: {i * 37} euro\n")
else:
    (out / "pratica.html").write_text(
        HEAD.format(t="Sportello pratiche") + "<p id=s>Stato: in attesa.</p>"
        "<button onclick=\"s.textContent='Stato: in attesa. Riprova.'\">Conferma</button>")
