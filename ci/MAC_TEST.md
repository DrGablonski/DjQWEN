# Bedienprüfung vor einer Mac-Veröffentlichung

Auf einem Mac mit einem frischen Benutzerkonto testen. Die automatisierten Tests
verwenden eine simulierte Audioausgabe und können die folgenden Punkte nicht bestätigen.

- Vollständige App außerhalb des Checkouts ohne Entwickler-Python und Homebrew starten.
  Einrichtungsdialog überspringen, erneut öffnen und einen lokalen Musikordner auswählen.
- Ohne Jellyfin und KI einen Titel suchen und über die Lautsprecher hören.
  Lautstärke, Pause, Kopfhörerwechsel, Medientasten und Menüleiste prüfen.
- Jellyfin verbinden, Einstellungen neu öffnen, mit der Tastatur suchen und zwischen
  Seiten wechseln. Bei getrennter Verbindung muss die App weiterhin lokale Titel zeigen.
- Einen Titel aus der Queue sofort starten. Er darf später nur erneut laufen, wenn er
  ein zweites Mal eingereiht wurde. Mehrere Einträge löschen und rückgängig machen.
- DJ mit einem Titel starten, während der Suche wieder ausschalten und auf unerwartete
  Titel achten. Ansage, Lautstärkeabsenkung und Übergang mit zwei Liedern prüfen.
- Titel als Favorit markieren, Reaktion des Bären mit reduzierter Bewegung prüfen.
  Neustarten und Favoriten, Verlauf und Warteschlange kontrollieren.
- Eine Playlist im Chat anlegen. Die aktuelle Wiedergabe muss unverändert bleiben.
  Chat leeren, danach darf „Spiel den zweiten“ keine alte Trefferliste verwenden.
- App beenden und prüfen, dass der eigene Kern endet. Erneut öffnen und einen belegten
  Port sowie eine ungültige Python-Auswahl testen. Die Meldung muss zur Behebung führen.
