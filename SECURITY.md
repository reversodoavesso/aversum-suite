# Security

Only the newest code on `main` gets fixes.

Please report a security problem **privately**, not in a public issue: [report a vulnerability](https://github.com/reversodoavesso/lioz-suite/security/advisories/new).
Say what an attacker can do, with which program and commit, and how to see it happen. Do not send real passwords or private files.

Reports are most welcome about what comes from elsewhere: archives, pictures, videos and PDFs, network folders, downloads and torrents, files sent
from nearby, pages in the browser, new versions of the suite, and agents doing what the user did not allow.

Known limits, not problems to report:

- The programs are not signed, and while `crates/apps/release.txt` has no key a build cannot tell a genuine installer from another one.
- The switches for agents bind an agent that comes through `agent.exe`. A program that already runs as the user can do what the user can.
- The lock screen is a screen saver. What protects the PC is Windows' own password.
