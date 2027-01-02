// In the app, the slider page gets its data from songs.bin, page.bin and the app's label
// file, not from the data files of the public page. Makes DATA and SPECIES as those files
// have them, then starts the page (explore() in explore.html).
{
  // The app shows the page from now on, with the percentage below or an error and Retry.
  if (EMBED) tell({ type: 'loading' });
  const wait = document.getElementById('wait');
  let over = false; // after an error, files that still arrive do not change the text
  const failed = text => {
    over = true;
    wait.setAttribute('role', 'alert');
    wait.textContent = `Couldn’t load the sounds (${text}).`;
    const b = document.createElement('button');
    b.textContent = 'Retry';
    b.onclick = () => location.reload();
    wait.append(b);
    b.focus();
  };
  (async () => {
    if (typeof NOISE === 'undefined' || typeof Songs === 'undefined' || typeof Keyboard === 'undefined') throw Error('a script is missing');
    // SIZE: the bytes of the three files, filled in by build_app.py. The page shows how much
    // of them has arrived.
    const SIZE = 2872279, had = [0, 0, 0], got = k => ({ got: n => { had[k] = n; if (!over) wait.textContent = `Loading ${Math.min(99, Math.floor((had[0] + had[1] + had[2]) / SIZE * 100))}%`; } });
    const first = Songs.songs(got(0)), [songs, page, text] = await Promise.all([first, Songs.page(got(1)), Songs.labels(first.then(s => s.labels), got(2))]);
    if (songs.n !== text.length || page.species.v2.length !== songs.n) throw Error('the files do not belong together');
    globalThis.DATA = page;
    globalThis.SPECIES = {
      ...page.species,
      // As in species-data.js: "English name|scientific name, if it is another|other names".
      rows: text.map(([latin, name], i) => [name, latin === name ? '' : latin, page.species.others[i] || ''].join('|')).join('\n'),
      known: songs.n, z: songs.z, v3: songs.v3, made: page.made,
    };
    document.documentElement.classList.remove('waiting');
    explore();
  })().catch(e => { document.documentElement.classList.add('waiting'); failed(e.message); });
}
