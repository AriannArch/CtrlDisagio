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

[mappings.KEY_F1]
action = "combo"
keys = ["KEY_LEFTCTRL", "KEY_A"]

[disabled]
keys = []

[passthrough]
keys = []
```

Ogni salvataggio dalla GUI crea un backup `default.toml.bak`; se una
configurazione non è valida, il demone conserva la precedente.

## Partenza automatica (systemd)

```bash
sudo cp ctrldisagio.service /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable --now ctrldisagio
journalctl -u ctrldisagio -f      # log in tempo reale
```

## Note

- Permessi: o root, oppure `sudo usermod -aG input "$USER"` e riloggati.
- Le sequenze di combinazioni si definiscono nel TOML (vedi `action = "sequence"`).
- Solo il demone intercetta la tastiera: la GUI, se chiusa, non consuma nulla.
