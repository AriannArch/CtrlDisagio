# CtrlDisagio — guida rapida

Remapper generico per tastiere su Linux: scegli la tastiera, clicchi il tasto
nella GUI, gli assegni una combinazione, salvi. Solo la tastiera scelta viene
intercettata; le altre restano intatte.

## Comandi

```bash
./target/release/ctrldisagio              # avvia il remapper (serve root o gruppo input)
./target/release/ctrldisagio --list-devices
./target/release/ctrldisagio --test       # vede gli eventi senza rimappare
./target/release/ctrldisagio --reload     # ricarica la config all'istanza attiva
./target/release/ctrldisagio-gui          # apre la GUI di configurazione
```

## Come si usa (3 passi)

1. **Apri la GUI**: `./target/release/ctrldisagio-gui`
2. **Scegli la tastiera** dal menu in alto ("Tastiera: …") e premi **Salva**
3. **Clicca un tasto** sul layout → due modi per assegnare:
   - **Assegna graficamente…** (consigliato): si apre una finestrella con
     una mini-tastiera — clicchi i modificatori (Ctrl/Shift/Alt restano
     attivati, verdi) e il tasto da eseguire, vedi l'anteprima, premi
     **Applica**. Nessun tasto selezionato + Applica = rimuove l'assegnazione.
   - **Assegna combinazione**: premi fisicamente la combo mentre la finestra
     GUI ha il focus (Esc annulla).

Colori dei tasti: **blu** = rimappato, **rosso** = disabilitato,
**verde** = passthrough esplicito, grigio = comportamento normale.

**Tap-hold** (tocco + tenuta): nel pannello editor c'è **"Tap-hold
(tocco + tenuta)"** — prima premi il tasto del *tocco* (singolo), poi la
combo della *tenuta*. Esempio: CapsLock → tocco = Esc, tenuta = Ctrl.
Se un altro tasto viene premuto mentre il tap-hold è "in attesa", conta
subito come tenuta (Ctrl+A funziona anche premendo A subito dopo Caps).
Il term di tenuta è 200 ms.

## Profili

La config supporta **3 profili** indipendenti di mapping. Nella GUI scegli il
profilo dalle tab **P1 / P2 / P3** in alto: quello evidenziato è il profilo
che stai modificando **e** quello attivo nel demone.

Ogni profilo può avere il **proprio tasto switch** (sezione "Tasto cambio
profilo" del pannello editor: clic su "Cattura tasto…" e premi il tasto
fisico desiderato, es. `KEY_F9`); se un profilo non ne ha uno, vale il
fallback globale. Quando lo premi la tastiera passa ciclicamente al profilo
successivo (1 → 2 → 3 → 1) e una notifica desktop ti mostra il profilo
attivo.

Nota: dopo aver impostato il tasto switch ricordati di salvare; se il demone
è attivo ricarica da solo la config. Il tasto switch viene "consumato" dal
remapper: non esegue più la sua funzione originale.

**Combo d'emergenza fisica**: se una mappa sbagliata ti blocca la tastiera,
tieni premuti **entrambi gli Shift per 2 secondi**: la modalità emergenza
(passthrough puro) si attiva/disattiva e una notifica te lo dice. Funziona
solo se gli Shift non sono mappati nel profilo attivo.

## Con il remapper attivo

Avvia prima il remapper, poi la GUI quando ti serve:

```bash
sudo ./target/release/ctrldisagio &       # demone
./target/release/ctrldisagio-gui          # GUI quando serve
```

Il demone rileva da solo le modifiche al file di configurazione: non serve
riavviare nulla dopo aver salvato dalla GUI.

Se durante la cattura di una combo vedi i tasti già rimappati, attiva la
modalità emergenza prima di catturare:

```bash
kill -USR1 $(pgrep ctrldisagio)   # passthrough puro (catturi i tasti fisici)
kill -USR2 $(pgrep ctrldisagio)   # riattiva le mappe
```

## Config

Tutto vive in `config/default.toml` (modificabile anche a mano):

```toml
[device]
name = ""      # vuoto = prima tastiera trovata; oppure il nome della tua
path = ""      # vuoto = ricerca automatica in /dev/input/by-id/

[profiles]
switch_key = "KEY_F9"   # vuoto = nessuno switch da tastiera

[profiles.0]
name = "Profilo 1"

[profiles.0.mappings]
KEY_F1.action = "combo"
KEY_F1.keys = ["KEY_LEFTCTRL", "KEY_A"]

[profiles.0.disabled]
keys = []

[profiles.0.passthrough]
keys = []

# [profiles.1] e [profiles.2] hanno la stessa struttura
```

Ogni salvataggio dalla GUI crea un backup `default.toml.bak`; se una
configurazione non è valida, il demone conserva la precedente.

## Partenza automatica (systemd)

Manuale:

```bash
sudo cp ctrldisagio.service /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable --now ctrldisagio
journalctl -u ctrldisagio -f      # log in tempo reale
```

Oppure, tutto in uno (binari in `/usr/local/bin`, regola udev, config in
`/etc/ctrldisagio/`, unit systemd generata con i percorsi giusti):

```bash
./install.sh
sudo systemctl enable --now ctrldisagio
```

## Note

- Permessi: o root, oppure `sudo usermod -aG input "$USER"` e riloggati.
- Le sequenze di combinazioni si definiscono nel TOML (vedi `action = "sequence"`).
- Il tap-hold a mano: `action = "tap_hold"` con `tap = "KEY_ESC"` e
  `hold = ["KEY_LEFTCTRL"]`.
- Il tasto switch è per profilo: `[profiles.1].switch_key = "KEY_F9"` (se
  manca, vale `[profiles].switch_key`).
- Solo il demone intercetta la tastiera: la GUI, se chiusa, non consuma nulla.
- La documentazione tecnica completa è in `DOCUMENTAZIONE.md`.
