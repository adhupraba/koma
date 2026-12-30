// Koma mock-up: fictional catalogue and procedural placeholder artwork.
// Every title, person and file here is invented. Artwork stands in for real posters and backdrops,
// which the app loads as images (Slint Image).
'use strict';

const HOUSE = '#1A0F14';

// pal = [light, mid, dark]; the room colour comes from pal[1] (see roomFor in app.js).
const CATALOGUE = [
  { id:'lantern', title:'The Lantern Keeper', year:2024, kind:'film', mins:112, genres:['Drama','Mystery'], cert:'12', res:'4K HDR', audio:'Dolby Atmos', rating:{tmdb:78, imdb:7.4, rt:91, aud:85}, pal:['#f2b45c','#7a3b2e','#140c10'], motif:'sun', progress:.28, added:9,
    tagline:'Some lights are kept for the ones who never come home.',
    desc:'A lighthouse keeper’s daughter returns to the island she fled at seventeen. The lamp is still lit and the logbook is still kept, and every entry is addressed to someone who never came home.',
    director:'Mira Halvorsen', writer:'Mira Halvorsen', music:'Sol Varga', editor:'Pia Lund',
    cast:[['Ines Okafor','Edda'],['Tomas Reyes','Arn'],['Ada Lindqvist','Young Edda'],['Kenji Arai','The Harbourmaster'],['Ruth Banner','Solveig'],['Leo Marsh','Pastor Holm']],
    file:{source:'Living room NAS', name:'The Lantern Keeper (2024)/The.Lantern.Keeper.2024.2160p.mkv', size:'48.2 GB', video:'HEVC Main 10, HDR10', dims:'3840 × 1606', audio:'TrueHD Atmos 7.1', bitrate:'61 Mbps', fps:'23.976 fps'} },
  { id:'tide', title:'Low Tide Signals', year:2023, kind:'film', mins:124, genres:['Sci-Fi','Thriller'], cert:'15', res:'4K Dolby Vision', audio:'Dolby Atmos', rating:{tmdb:74, imdb:7.1, rt:84, aud:79}, pal:['#7fd3e6','#1d4f73','#081520'], motif:'tide', progress:0, added:2,
    tagline:'Tomorrow is already on the air.',
    desc:'Every night at low tide, a coastal radio station receives tomorrow’s weather report. When it forecasts a storm no chart has ever shown, the night operator starts writing back.',
    director:'Samuel Achterberg', cast:[['Noor Haddad','Marit'],['Felix Brandt','Okke'],['June Park','Dr Saal']] },
  { id:'orchard', title:'Orchard of Glass', year:1987, kind:'film', mins:98, genres:['Thriller'], cert:'18', res:'1080p', audio:'Stereo', rating:{tmdb:69, imdb:6.8, rt:77, aud:70}, pal:['#e9d58a','#5e6b2f','#141709'], motif:'bloom', progress:0, added:40,
    tagline:'Nothing here has ever fallen.', desc:'A glassblower’s apprentice discovers why no fruit has ever fallen in the old orchard, and why the master never lets her work past dark.',
    director:'Claude Ferrand', cast:[['Marion Vesque','Lise'],['Paul Ardent','Master Corvel']] },
  { id:'north', title:'North of Nowhere', year:2021, kind:'film', mins:131, genres:['Western'], cert:'15', res:'4K HDR', audio:'5.1', rating:{tmdb:72, imdb:7.0, rt:88, aud:76}, pal:['#f0a374','#6d3a52','#1a0f1c'], motif:'peaks', progress:.64, added:30,
    tagline:'The map keeps growing.', desc:'Two surveyors are sent to map a quiet valley before the railway arrives. Each morning their chains measure it a little longer, and each night the camp fire is a little further away.',
    director:'Hal Corrigan', cast:[['Dana Whitlock','Ruth Cole'],['Eli Stone','Abner Pike']] },
  { id:'moons', title:'Paper Moons', year:2019, kind:'film', mins:101, genres:['Romance','Comedy'], cert:'12', res:'1080p', audio:'5.1', rating:{tmdb:70, imdb:6.9, rt:82, aud:88}, pal:['#f3e7c4','#3a4a8c','#0c1030'], motif:'moon', progress:0, added:5,
    tagline:'She painted the moon. He kept standing in front of it.', desc:'A stage-set painter falls for the actor who keeps stepping in front of her moon. She has one week of shows to paint him out of the scenery, or into it.',
    director:'Yuna Sato', cast:[['Rosa Imbert','Clara'],['Milo Grant','Teo']] },
  { id:'platform', title:'The Ninth Platform', year:2022, kind:'film', mins:117, genres:['Thriller','Mystery'], cert:'15', res:'4K HDR', audio:'Dolby Atmos', rating:{tmdb:75, imdb:7.3, rt:86, aud:81}, pal:['#ffd36b','#2f3a46','#0b0f14'], motif:'rails', progress:0, added:3,
    tagline:'Last train. Wrong stop.', desc:'The last train of the night stops at a platform that isn’t on any map. Only one passenger gets off, and the train won’t leave until she comes back.',
    director:'Viktor Ilić', cast:[['Ana Ross','Vera'],['Bram Oyelaran','The Guard']] },
  { id:'saltwater', title:'Saltwater Hymns', year:2020, kind:'film', mins:89, genres:['Documentary'], cert:'PG', res:'4K', audio:'5.1', rating:{tmdb:80, imdb:7.8, rt:97, aud:89}, pal:['#a8e6cf','#2f6f73','#0b1d1f'], motif:'waves', progress:0, added:4,
    tagline:'The sea sings back.', desc:'Fishing villages along a northern coast still sing to the sea before every launch. This film records the songs, and what the sea sings back.',
    director:'Ingrid Moe', cast:[] },
  { id:'kite', title:'Kite Season', year:2018, kind:'film', mins:93, genres:['Family'], cert:'U', res:'1080p', audio:'Stereo', rating:{tmdb:73, imdb:7.0, rt:90, aud:86}, pal:['#ffcf5c','#e2573b','#2b1a12'], motif:'kite', progress:0, added:6,
    tagline:'One summer. One hill.', desc:'Three cousins have one summer to win back the hill from the older kids, armed with a kite their grandmother swears has never touched the ground.',
    director:'Ben Achebe', cast:[['Lola Fenn','Bea'],['Iggy Hart','Sol']] },
  { id:'glasshouse', title:'The Glasshouse Winter', year:2016, kind:'film', mins:108, genres:['Drama'], cert:'12', res:'1080p', audio:'5.1', rating:{tmdb:71, imdb:7.2, rt:83, aud:78}, pal:['#cfe8ef','#3c6d7a','#0d1a1f'], motif:'bloom', progress:1, added:120,
    tagline:'Keep the frost outside.', desc:'A botanist and her estranged son spend one winter keeping a glasshouse of rare plants alive through a power cut that lasts far longer than anyone said.',
    director:'Agnes Bloom', cast:[['Hilde Varn','Ingrid'],['Oskar Laine','Jon']] },
  { id:'copper', title:'Copper Line', year:2020, kind:'film', mins:119, genres:['Thriller'], cert:'15', res:'4K HDR', audio:'Dolby Atmos', rating:{tmdb:73, imdb:7.1, rt:80, aud:77}, pal:['#ff9a5c','#5a2d22','#140a08'], motif:'rails', progress:0, added:12,
    tagline:'Every call is recorded.', desc:'A night operator on a failing telephone exchange overhears a call that hasn’t happened yet, and has until morning to find the line it came from.',
    director:'Rafe Duarte', cast:[['Nina Kovač','Iris'],['Sam Ojo','Mr Penn']] },
  { id:'quiet', title:'A Quiet Frequency', year:2025, kind:'film', mins:126, genres:['Sci-Fi'], cert:'12', res:'4K Dolby Vision', audio:'Dolby Atmos', rating:{tmdb:79, imdb:7.6, rt:92, aud:84}, pal:['#b6f0d8','#22585a','#081414'], motif:'tide', progress:0, added:1,
    tagline:'Listen before it listens back.', desc:'Radio astronomers on a remote plateau pick up a signal that only arrives when nobody is listening for it.',
    director:'Lena Okoye', cast:[['Mara Quist','Dr Hale'],['Joon Seo','Pell']] },
  { id:'hollow', title:'Hollow Season', year:2017, kind:'film', mins:96, genres:['Mystery'], cert:'15', res:'1080p', audio:'5.1', rating:{tmdb:66, imdb:6.5, rt:71, aud:64}, pal:['#e6e0c8','#4b4a6a','#0e0d18'], motif:'moon', progress:0, added:200,
    tagline:'The harvest came early.', desc:'In a village where the harvest moon rises twice, a schoolteacher counts the children and comes up one short.',
    director:'Petra Malm', cast:[['Clea Dorn','Miss Ahl']] },
  { id:'saint', title:'Saint Ivo’s Bell', year:1994, kind:'film', mins:104, genres:['Drama'], cert:'PG', res:'1080p', audio:'Stereo', rating:{tmdb:74, imdb:7.3, rt:87, aud:82}, pal:['#ffd890','#8a5a2a','#1a1008'], motif:'sun', progress:1, added:300,
    tagline:'It rings once a year.', desc:'A mountain parish has rung its bell once a year for four centuries. This year, the bell-ringer refuses.',
    director:'Tobias Renn', cast:[['Ugo Ferri','Ivo'],['Alma Sterk','Mother Agathe']] },
  { id:'delta', title:'Red Delta', year:2021, kind:'film', mins:113, genres:['Thriller'], cert:'15', res:'4K HDR', audio:'5.1', rating:{tmdb:70, imdb:6.9, rt:79, aud:73}, pal:['#ff7a6b','#6a2030','#160810'], motif:'peaks', progress:0, added:18,
    tagline:'The river remembers.', desc:'A hydrologist mapping a drying river delta finds that its channels spell out the same coordinates every spring.',
    director:'Kai Brandt', cast:[['Sade Inu','Tomi'],['Vik Aro','Halberd']] },
  { id:'orbit', title:'Small Orbit', year:2024, kind:'film', mins:91, genres:['Family','Sci-Fi'], cert:'U', res:'4K', audio:'5.1', rating:{tmdb:77, imdb:7.3, rt:93, aud:90}, pal:['#fff0b0','#3b6fb0','#0a1426'], motif:'moon', progress:0, added:7,
    tagline:'Some moons are very small.', desc:'A girl builds a moon in her back garden. It is small, it is lopsided, and it is slowly drifting toward the neighbours’ greenhouse.',
    director:'Fern Abara', cast:[['Pip Laurent','Juno'],['Ezra Kale','Dad']] },
  { id:'harbour', title:'Harbour Lights', year:2015, kind:'film', mins:110, genres:['Romance'], cert:'12', res:'1080p', audio:'Stereo', rating:{tmdb:68, imdb:6.7, rt:74, aud:80}, pal:['#ffcf9e','#7a4a6a','#140c18'], motif:'waves', progress:0, added:90,
    tagline:'Every ferry comes back.', desc:'Two ferry pilots on opposite routes meet for ninety seconds a day, in the middle of the harbour.',
    director:'Elodie Marchetti', cast:[['Anouk Pell','Mira'],['Dario Vance','Luca']] },
  { id:'ledger', title:'The Ledger', year:2019, kind:'film', mins:122, genres:['Thriller'], cert:'15', res:'4K', audio:'5.1', rating:{tmdb:72, imdb:7.2, rt:85, aud:75}, pal:['#d8f06a','#3a4a20','#0e1208'], motif:'grid', progress:0, added:60,
    tagline:'Every debt is written down.', desc:'A junior auditor finds a ledger that balances perfectly, which is how she knows something terrible has been hidden in it.',
    director:'Wes Achor', cast:[['Hana Lowe','Ruth'],['Ian Pratt','Mr Gale']] },
  { id:'paper', title:'Houses Made of Paper', year:2023, kind:'film', mins:97, genres:['Comedy'], cert:'12', res:'4K', audio:'5.1', rating:{tmdb:71, imdb:6.9, rt:88, aud:83}, pal:['#ffd0e0','#a0506e','#22101a'], motif:'kite', progress:0, added:15,
    tagline:'Some assembly required.', desc:'An architect who designs only paper models is hired, by mistake, to build a real house in nine weeks.',
    director:'Coco Imai', cast:[['Lotte Vries','Fen'],['Mats Arlo','Henk']] },
  { id:'atlas', title:'Atlas of Rain', year:2022, kind:'film', mins:84, genres:['Documentary'], cert:'U', res:'4K HDR', audio:'5.1', rating:{tmdb:82, imdb:8.0, rt:96, aud:91}, pal:['#9ad0ff','#2a4a7a','#0a1222'], motif:'map', progress:0, added:25,
    tagline:'Where the water goes.', desc:'A year following one storm system across four continents, told by the people who wait for it.',
    director:'Ruth Okonjo', cast:[] },
  { id:'ember', title:'Ember Road', year:2018, kind:'film', mins:118, genres:['Western'], cert:'15', res:'1080p', audio:'5.1', rating:{tmdb:69, imdb:6.8, rt:76, aud:72}, pal:['#ffb066','#7a3a1e','#1a0c06'], motif:'peaks', progress:.15, added:45,
    tagline:'Keep the fire behind you.', desc:'A drover guides a wagon train across a burnt plain, following the only road the fire left.',
    director:'Hal Corrigan', cast:[['Eli Stone','Cade'],['Wren Holt','Nell']] },
  // shows
  { id:'static', title:'Static Bloom', year:2022, kind:'show', seasons:2, mins:48, genres:['Sci-Fi','Drama'], cert:'15', res:'4K HDR', audio:'5.1', rating:{tmdb:81, imdb:8.2, rt:93, aud:90}, pal:['#ff8fb4','#5a2a8a','#120a24'], motif:'grid', progress:.42, next:{s:2,e:4}, added:10,
    tagline:'Stay tuned.', desc:'Every television in the city shows the same flower, opening a little more each night. In “Interference”, the signal reaches the lighthouse, and for the first time someone answers it.',
    director:'Created by Ola Brekke', cast:[['Saskia Moor','Lin'],['Dev Patil','Arjun'],['Hana Kim','Yoo-jin']],
    eps:{1:['Bud','Test Pattern','Snow','Late Broadcast','Rerun','Night Shift','Off Air','Full Bloom'], 2:['Static','Channel Seven','Antenna','Interference','Dead Air','Overnight','The Sixth Petal','Sign-Off']} },
  { id:'carto', title:'Midnight Cartography', year:2023, kind:'show', seasons:1, mins:52, genres:['Mystery'], cert:'15', res:'4K', audio:'5.1', rating:{tmdb:77, imdb:7.6, rt:89, aud:83}, pal:['#c9b8ff','#33406e','#0c0f22'], motif:'map', progress:.12, next:{s:1,e:3}, added:14,
    tagline:'Draw it and it will be there.', desc:'A mapmaker draws streets that appear the next morning. The city council would like her to stop. The people living on them would not.',
    director:'Created by Ruth Okonjo', cast:[['Pia Lund','Odile'],['Omar Said','Inspector Raff']],
    eps:{1:['Uncharted','North Arrow','The Blank Quarter','Contour','Scale','Legend']} },
  { id:'ferry', title:'The Night Ferry', year:2019, kind:'show', seasons:3, mins:44, genres:['Drama'], cert:'12', res:'1080p', audio:'5.1', rating:{tmdb:76, imdb:7.7, rt:90, aud:85}, pal:['#9fe0ff','#2d4f6e','#08121c'], motif:'waves', progress:0, added:70,
    tagline:'Crossings, nightly.', desc:'The crew and regulars of the last ferry between two islands, one crossing at a time.',
    director:'Created by Signe Aal', cast:[['Bo Lind','Captain Aas'],['Tuva Rem','Kari']],
    eps:{1:['First Crossing','Fog','The Passenger','Car Deck','Lifeboat Drill','Last Call'],2:['Ice','Overbooked','Stowaway','Deck Chairs','Lights Out','Harbour'],3:['New Route','Rough Water','Return','Home Port']} },
  { id:'bureau', title:'Bureau of Small Mercies', year:2021, kind:'show', seasons:2, mins:30, genres:['Comedy'], cert:'12', res:'4K', audio:'5.1', rating:{tmdb:79, imdb:7.9, rt:95, aud:88}, pal:['#ffe39a','#6a5a2a','#14110a'], motif:'grid', progress:0, added:22,
    tagline:'Please take a number.', desc:'A government office that handles complaints too small for anyone else: lost umbrellas, rude pigeons and the man who wants his Tuesday back.',
    director:'Created by Imke Bos', cast:[['Gus Hale','Mr Brill'],['Lula Bey','Agnes']],
    eps:{1:['Form 7B','Umbrellas','Pigeons','Tuesday','Queue','Stamp'],2:['Reorganisation','Lost Property','Holiday Cover','The Audit','Retirement','Number 1']} },
  { id:'tower', title:'Signal Tower', year:2025, kind:'show', seasons:1, mins:50, genres:['Thriller'], cert:'15', res:'4K HDR', audio:'Dolby Atmos', rating:{tmdb:74, imdb:7.4, rt:86, aud:80}, pal:['#ffd36b','#3a2f46','#0f0b14'], motif:'rails', progress:0, added:2,
    tagline:'Someone is still transmitting.', desc:'A decommissioned signal tower starts broadcasting again, on a frequency only the old operators remember.',
    director:'Created by Nils Varo', cast:[['Edie Marr','Joan'],['Rui Pato','Teodor']],
    eps:{1:['Power On','Carrier','Call Sign','Interference','Static','Sign-Off']} },
];
const byId = id => CATALOGUE.find(x => x.id === id);
const FILMS = CATALOGUE.filter(x => x.kind === 'film');
const SHOWS = CATALOGUE.filter(x => x.kind === 'show');

// Episodes: watched before the "next" episode, partly watched at it.
function episodes(show, season) {
  const titles = (show.eps && show.eps[season]) || [];
  return titles.map((t, i) => {
    const e = i + 1;
    const before = show.next && (season < show.next.s || (season === show.next.s && e < show.next.e));
    const at = show.next && season === show.next.s && e === show.next.e;
    return { s: season, e, title: t, mins: show.mins + ((i * 7) % 9) - 4, progress: before ? 1 : at ? show.progress : 0,
      aired: (show.year + season - 1) + '-0' + (1 + (i % 9)) + '-' + String(10 + i * 2).padStart(2, '0'),
      desc: 'Episode ' + e + ' of season ' + season + ' of ' + show.title + '. ' + (at ? show.desc : 'A self-contained story that moves the season’s mystery one step closer.') };
  });
}

const SOURCES = [
  { id:'local', name:'This computer', kind:'Folder', icon:'ph-desktop', path:'Videos', items:31, state:'ok', hourly:true },
  { id:'nas', name:'Living room NAS', kind:'SMB share', icon:'ph-hard-drives', path:'smb://nas.local/media', items:118, state:'ok' },
  { id:'server', name:'Home media server', kind:'Media server', icon:'ph-broadcast', path:'http://192.0.2.10:8096', items:64, state:'ok' },
  { id:'travel', name:'Travel drive', kind:'External drive', icon:'ph-usb', path:'/media/travel', items:0, state:'offline' },
];
// One source in each status, for the screens of the mock-up menu only.
const STATE_SOURCES = [
  { id:'new', name:'New folder', kind:'Folder', icon:'ph-desktop', items:0, state:'looking' },
  { id:'shows', name:'Shows', kind:'Folder', icon:'ph-desktop', items:240, state:'ok' },
  { id:'busy', name:'Concerts', kind:'Folder', icon:'ph-desktop', items:12, state:'scanning' },
  { id:'away', name:'Travel drive', kind:'Folder', icon:'ph-desktop', items:58, state:'offline' },
  { id:'films', name:'Films', kind:'Folder', icon:'ph-desktop', items:37, state:'empty' },
];
const FOLDERS = {
  nas: { name:'Living room NAS', folders:['Films','Shows','Concert films','Animation','Home video'], media:['lantern','platform','copper','ember'], loose:['Holiday 2019 – beach.mp4','Recital rehearsal.mkv'] },
  local: { name:'This computer', folders:['Downloads','Screen recordings'], media:['quiet','orbit','paper'], loose:['interview-take-3.mov'] },
  server: { name:'Home media server', folders:['Films','Shows','Kids'], media:['tide','moons','saltwater','kite'], loose:[] },
};

// Files whose name fits several titles, or none well: listed for review, not guessed.
const REVIEW = [
  { name:'The.Lantern.2024.1080p.mkv', title:'The Lantern', year:2024, ids:['lantern','quiet'] },
  { name:'Tide Signals (2022).mkv', title:'Tide Signals', year:2022, ids:['tide','saltwater'] },
  { name:'Paper.2023.720p.mkv', title:'Paper', year:2023, ids:['paper','carto'] },
  { name:'Moons 2021.mp4', title:'Moons', year:2021, ids:['moons','orbit','north'] },
];

const CHAPTERS = [[0,'Opening titles'],[20,'Over the desert'],[42,'The window'],[63,'The storm'],[85,'Corridors'],[104,'Night watch'],[126,'The crew'],[145,'Homecoming']];
const CUES = [[3,8,'You kept it lit. All these years.'],[10,14,'Someone had to.'],[22,27,'The logbook says you never missed a night.'],[29,33,'I missed one.'],[44,49,'The night you left.'],[66,71,'Do you see that? Past the headland.'],[73,77,'Ships don’t come this way any more.'],[88,93,'Then who is it for?'],[107,112,'Keep it burning a little longer.'],[128,133,'It’s nearly morning.'],[147,152,'Welcome home, Edda.']];

// Procedural poster/backdrop art (placeholder for real artwork images).
function art(f, w, h, o = {}) {
  const [a, b, c] = f.pal, id = f.id + w + 'x' + h + (o.k || '');
  const g = '<defs><linearGradient id="g' + id + '" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="' + c + '"/><stop offset=".55" stop-color="' + b + '"/><stop offset="1" stop-color="' + c + '"/></linearGradient>' +
    '<radialGradient id="r' + id + '" cx=".5" cy=".5" r=".5"><stop offset="0" stop-color="' + a + '"/><stop offset="1" stop-color="' + a + '" stop-opacity="0"/></radialGradient>' +
    '<filter id="n' + id + '"><feTurbulence type="fractalNoise" baseFrequency=".9" numOctaves="2" stitchTiles="stitch"/><feColorMatrix values="0 0 0 0 1  0 0 0 0 1  0 0 0 0 1  0 0 0 .07 0"/></filter></defs>';
  let m = '';
  const W = w, H = h, cx = W * (o.cx ?? .5), mn = Math.min(W, H), sw = d => Math.max(1, W / d);
  switch (f.motif) {
    case 'sun': m = '<circle cx="' + cx + '" cy="' + H*.48 + '" r="' + mn*.28 + '" fill="url(#r' + id + ')"/><circle cx="' + cx + '" cy="' + H*.48 + '" r="' + mn*.12 + '" fill="' + a + '"/><rect y="' + H*.62 + '" width="' + W + '" height="' + H*.38 + '" fill="' + c + '" opacity=".85"/><path d="M' + (cx-W*.02) + ' ' + H*.62 + ' L' + (cx-W*.015) + ' ' + H*.4 + ' L' + (cx+W*.015) + ' ' + H*.4 + ' L' + (cx+W*.02) + ' ' + H*.62 + 'Z" fill="' + c + '"/>'; break;
    case 'tide': for (let i = 0; i < 9; i++) { const y = H*(.45+i*.06); m += '<path d="M0 ' + y + ' Q ' + W*.25 + ' ' + (y-H*.03) + ' ' + W*.5 + ' ' + y + ' T ' + W + ' ' + y + '" stroke="' + a + '" stroke-opacity="' + (.9-i*.09) + '" stroke-width="' + sw(220) + '" fill="none"/>'; } m += '<circle cx="' + W*.7 + '" cy="' + H*.25 + '" r="' + mn*.05 + '" fill="' + a + '"/>'; break;
    case 'bloom': for (let i = 6; i > 0; i--) m += '<circle cx="' + cx + '" cy="' + H*.45 + '" r="' + mn*i*.06 + '" fill="none" stroke="' + a + '" stroke-opacity="' + (.15+i*.08) + '" stroke-width="' + sw(160) + '"/>'; m += '<circle cx="' + cx + '" cy="' + H*.45 + '" r="' + mn*.05 + '" fill="' + a + '"/>'; break;
    case 'peaks': m = '<circle cx="' + W*.68 + '" cy="' + H*.3 + '" r="' + mn*.1 + '" fill="' + a + '" opacity=".9"/><path d="M0 ' + H*.7 + ' L' + W*.25 + ' ' + H*.42 + ' L' + W*.42 + ' ' + H*.6 + ' L' + W*.62 + ' ' + H*.35 + ' L' + W + ' ' + H*.68 + ' V' + H + ' H0Z" fill="' + b + '"/><path d="M0 ' + H*.82 + ' L' + W*.3 + ' ' + H*.6 + ' L' + W*.55 + ' ' + H*.78 + ' L' + W*.8 + ' ' + H*.58 + ' L' + W + ' ' + H*.74 + ' V' + H + ' H0Z" fill="' + c + '"/>'; break;
    case 'moon': m = '<circle cx="' + cx + '" cy="' + H*.4 + '" r="' + mn*.2 + '" fill="' + a + '"/><circle cx="' + (cx+mn*.08) + '" cy="' + H*.36 + '" r="' + mn*.19 + '" fill="' + b + '"/>'; for (let i = 0; i < 24; i++) m += '<circle cx="' + (i*97%100)/100*W + '" cy="' + (i*53%60)/100*H + '" r="' + Math.max(.6, W/400) + '" fill="' + a + '" opacity=".7"/>'; break;
    case 'grid': for (let i = 0; i <= 12; i++) { const x = W*i/12; m += '<line x1="' + cx + '" y1="' + H*.45 + '" x2="' + (x*1.6-W*.3) + '" y2="' + H + '" stroke="' + a + '" stroke-opacity=".45" stroke-width="' + sw(300) + '"/>'; } for (let j = 1; j < 7; j++) { const y = H*.45+H*.55*Math.pow(j/7,1.8); m += '<line x1="0" y1="' + y + '" x2="' + W + '" y2="' + y + '" stroke="' + a + '" stroke-opacity=".35" stroke-width="' + sw(300) + '"/>'; } m += '<circle cx="' + cx + '" cy="' + H*.36 + '" r="' + mn*.14 + '" fill="url(#r' + id + ')"/>'; break;
    case 'rails': m = '<path d="M' + W*.2 + ' ' + H + ' L' + (cx-W*.01) + ' ' + H*.42 + ' L' + (cx+W*.01) + ' ' + H*.42 + ' L' + W*.8 + ' ' + H + 'Z" fill="' + b + '"/>'; for (let i = 0; i < 7; i++) { const y = H*(.5+i*.075); m += '<circle cx="' + W*.12 + '" cy="' + y + '" r="' + Math.max(1.5, W/120)*(1+i*.3) + '" fill="' + a + '"/>'; } m += '<circle cx="' + cx + '" cy="' + H*.42 + '" r="' + mn*.09 + '" fill="url(#r' + id + ')"/>'; break;
    case 'waves': for (let i = 0; i < 6; i++) { const y = H*(.35+i*.11); m += '<path d="M0 ' + y + ' C ' + W*.2 + ' ' + (y-H*.08) + ', ' + W*.4 + ' ' + (y+H*.08) + ', ' + W*.6 + ' ' + y + ' S ' + W + ' ' + (y-H*.06) + ', ' + W + ' ' + y + ' V' + H + ' H0Z" fill="' + (i%2?b:c) + '" opacity="' + (.5+i*.08) + '"/>'; } m += '<circle cx="' + W*.3 + '" cy="' + H*.2 + '" r="' + mn*.06 + '" fill="' + a + '"/>'; break;
    case 'kite': m = '<path d="M' + W*.6 + ' ' + H*.18 + ' L' + W*.72 + ' ' + H*.32 + ' L' + W*.6 + ' ' + H*.5 + ' L' + W*.48 + ' ' + H*.32 + 'Z" fill="' + a + '"/><path d="M' + W*.6 + ' ' + H*.5 + ' C ' + W*.5 + ' ' + H*.65 + ', ' + W*.7 + ' ' + H*.72 + ', ' + W*.4 + ' ' + H*.92 + '" stroke="' + a + '" stroke-width="' + sw(250) + '" fill="none"/><path d="M0 ' + H*.86 + ' Q ' + W*.5 + ' ' + H*.72 + ' ' + W + ' ' + H*.86 + ' V' + H + ' H0Z" fill="' + b + '"/>'; break;
    case 'map': for (let i = 1; i < 9; i++) m += '<ellipse cx="' + (W*.45+i*W*.01) + '" cy="' + (H*.5-i*H*.006) + '" rx="' + W*i*.06 + '" ry="' + H*i*.04 + '" fill="none" stroke="' + a + '" stroke-opacity="' + (.7-i*.06) + '" stroke-width="' + sw(260) + '"/>'; m += '<circle cx="' + W*.45 + '" cy="' + H*.5 + '" r="' + Math.max(2, W/90) + '" fill="' + a + '"/>'; break;
  }
  if (o.dx) m = '<g transform="translate(' + (o.dx * W) + ' ' + (Math.abs(o.dx) * H * .3) + ')">' + m + '</g>';
  return '<svg viewBox="0 0 ' + W + ' ' + H + '" preserveAspectRatio="xMidYMid slice" width="100%" height="100%" xmlns="http://www.w3.org/2000/svg">' + g + '<rect width="' + W + '" height="' + H + '" fill="url(#g' + id + ')"/>' + m + '<rect width="' + W + '" height="' + H + '" filter="url(#n' + id + ')"/></svg>';
}
