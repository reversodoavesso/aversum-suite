# Privacy

The suite has no telemetry, no usage statistics, no crash reports and no account, and it has no server of its own. The only connection it makes
to the internet before you ask for something is the daily look for a new version, which you can turn off. These are all the connections it can make:

| Program | Connects to | When | What is sent |
|---|---|---|---|
| Browser | The pages you open, and Google for a search from the address field | You open or search something | What any browser sends. Cookies and history stay on the PC |
| Browser, bookmark sync | Your own Google Drive | Only after you connect it, then every 10 minutes while the browser is open | Your bookmarks, encrypted with a phrase only you know |
| Browser, vault | Bitwarden, through its own program, which you install | You open the vault | What that program sends |
| Dock | Google, in your browser | You choose "search the web" in the launcher | The words you typed |
| Dock, Calendar | The address of each web calendar you follow | Only after you follow one: about once an hour while the dock runs, and when the Calendar opens | An ordinary request |
| Dock, Agorel Central | GitHub, where new versions are published | Once a day (every hour while it does not answer), and when Agorel Central opens; the daily look can be turned off there. A version is only downloaded when you press Update or Install | An ordinary request, with nothing about you. GitHub sees your IP address, as any site does |
| Downloads | The addresses you give it | You add a download | An ordinary request |
| Downloads, tracker lists | Public tracker lists on GitHub (`raw.githubusercontent.com`) and the tracker addresses you test | Only when you ask to fetch curated public tracker lists or test tracker reachability | An ordinary HTTP/UDP reachability request; never your private torrent trackers |
| Downloads, trackers of one torrent | The trackers you have and those the torrent names | Only when you press Ask on the trackers page | The torrent's info hash, in a scrape request. Never sent to the trackers of a private site |
| Downloads, sources and subscriptions | The search sites, feeds and Torznab addresses you add, and the catalog feeds of Academic Torrents (`academictorrents.com`) once you add them | You search, test a source, preview a rule, or a subscription you turned on comes due (every 15 minutes at the soonest), also with the window closed | The words of the search, and the sign-in you gave that source |
| Downloads, details | Wikidata (`wikidata.org`), Open Library (`openlibrary.org`) or MusicBrainz (`musicbrainz.org`) | Off until you turn on "Detalhes de catálogos abertos". Then only when you press Details on a result, at most once a second; answers are kept on the PC | The title of that result |
| Downloads, torrents | Trackers, the public DHT network and other people's computers | After you add a torrent, and from then on each time the app opens, even when none is left | Your IP address, which torrent it is, and parts of it, also while it is still coming. Sending a finished one on is off unless you choose it |
| Downloads, torrents through a proxy | The SOCKS5 proxy you give, and through it the peers and HTTP trackers | Only when you set a proxy; from the next start | What the torrents send, to the proxy. The DHT, UDP trackers and web seeds are turned off then, since they would leave without it. Tracker tests and scrapes of the trackers page still go directly |
| Downloads, videos of a page | What your own yt-dlp reaches for the address you give | Only when you press "Vídeo da página". yt-dlp is never fetched or updated by the suite | What yt-dlp sends: see its own documentation |
| Send nearby | Devices on your local network | While you have it on and its window is open | To everyone on the network, not encrypted: the name of the PC, a device id, its system and its kind of connection. To the device you choose: the files, encrypted |
| Settings, programs | Windows' winget | You search for, install or update a program | What winget sends |
| Files | Servers, shares and Git repositories you open | You open them | Your sign-in for them. FTP is not encrypted; SFTP is |
| Agents | Nothing by itself | You allow an app and an agent asks for something | What the app answers goes to the agent, which may be a service on the internet |

WebView2, which draws the browser's pages, and winget are Microsoft's and may contact Microsoft by themselves. The other programs open a link in your
browser when you click it.

The code inherited by the file manager also has a store of add-ons and themes, updates, a speed test and a weather panel that connect to other
places. They are switched off in the suite.

Settings are in `%APPDATA%\Aversum`, and those of the file manager in the `data` folder where the suite is installed. They stay when you uninstall it.
