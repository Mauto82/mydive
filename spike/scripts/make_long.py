"""Files for tasks-long.toml: usage make_long.py pages|invoices|stuck DIR"""
import sys
from pathlib import Path

HEAD = "<!doctype html><meta charset=utf-8><title>{t}</title><h1>{t}</h1>"
AGENCIES = [("Lunaria", 790, 8), ("Borea", 645, 12), ("Mirtilla", 1130, 6), ("Zefiro", 870, 10),
            ("Corallo", 955, 14), ("Ondina", 720, 9), ("Tramontana", 1285, 7), ("Salgemma", 510, 16)]
INVOICES = [("Bianchi", 231), ("Ferri", 487), ("Greco", 118), ("Longo", 902), ("Marini", 354),
            ("Neri", 676), ("Pace", 541), ("Riva", 829), ("Sala", 263), ("Testa", 790)]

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
elif what == "invoices":
    for i, (n, number) in enumerate(INVOICES, 1):
        (out / f"doc-{i:02}.txt").write_text(f"FATTURA\nNumero: {number}\nCliente: {n}\nTotale: {i * 37} euro\n")
else:
    (out / "pratica.html").write_text(
        HEAD.format(t="Sportello pratiche") + "<p id=s>Stato: in attesa.</p>"
        "<button onclick=\"s.textContent='Stato: in attesa. Riprova.'\">Conferma</button>")
