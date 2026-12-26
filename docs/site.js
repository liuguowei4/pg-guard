(() => {
  const root = document.documentElement;
  const zh = root.lang === 'zh-CN';
  const menu = document.querySelector('.menu');
  const nav = document.querySelector('#navigation');
  const language = document.querySelector('.language');
  const tabs = [...document.querySelectorAll('[role=tab]')];
  const demos = tabs.map(tab => tab.id.slice('tab-'.length));
  const screen = document.querySelector('.screen');
  const slot = document.querySelector('.media-slot');
  const dialog = document.querySelector('dialog');
  const images = demos.map(name => document.getElementById('demo-' + name));
  const stills = images.map(image => image.src);
  const reduced = matchMedia('(prefers-reduced-motion: reduce)');
  let active = 0;
  let play = !reduced.matches;
  let inView = false;

  function showMenu(open) {
    menu.setAttribute('aria-expanded', String(open));
    nav.classList.toggle('open', open);
  }

  menu.addEventListener('click', event => {
    const opening = !nav.classList.contains('open');
    showMenu(opening);
    if (opening && event.detail === 0) nav.querySelector('a').focus();
  });
  document.addEventListener('click', event => {
    if (!menu.contains(event.target)) showMenu(false);
  });
  document.addEventListener('keydown', event => {
    if (event.key === 'Escape' && nav.classList.contains('open')) {
      showMenu(false);
      menu.focus();
    }
  });

  // Keep the selected demo and section when switching languages.
  function syncLanguage() {
    const target = new URL(language.href);
    target.search = active === 0 ? '' : '?demo=' + demos[active];
    target.hash = location.hash;
    language.href = target.href;
  }
  window.addEventListener('hashchange', syncLanguage);

  function showMedia() {
    const image = images[active];
    const animated = play && (inView || dialog.open);
    if (animated && image.src === stills[active]) image.src = image.dataset.gif;
    if (!animated && image.src !== stills[active]) image.src = stills[active];
    screen.classList.toggle('playing', animated);
    screen.querySelector('.clock').textContent = animated
      ? 'GIF · ' + image.dataset.duration + (zh ? ' 秒' : ' s')
      : (zh ? '静态截图' : 'Screenshot');
  }

  function select(index, updateUrl = true) {
    active = index;
    tabs.forEach((tab, i) => {
      tab.tabIndex = i === index ? 0 : -1;
      tab.setAttribute('aria-selected', String(i === index));
      document.getElementById(tab.getAttribute('aria-controls')).hidden = i !== index;
      images[i].hidden = i !== index;
      if (i !== index && images[i].src !== stills[i]) images[i].src = stills[i];
    });
    showMedia();
    if (updateUrl && location.protocol !== 'file:') {
      const url = new URL(location.href);
      if (active === 0) url.searchParams.delete('demo');
      else url.searchParams.set('demo', demos[active]);
      url.hash = 'demos';
      history.replaceState(history.state, '', url);
    }
    syncLanguage();
  }

  tabs.forEach((tab, index) => {
    tab.addEventListener('click', () => select(index));
    tab.addEventListener('keydown', event => {
      const keys = { ArrowRight: (index + 1) % tabs.length, ArrowLeft: (index + tabs.length - 1) % tabs.length, Home: 0, End: tabs.length - 1 };
      const columns = tabs.filter(item => item.offsetTop === tabs[0].offsetTop).length;
      if (columns < tabs.length) {
        keys.ArrowDown = (index + columns) % tabs.length;
        keys.ArrowUp = (index + tabs.length - columns) % tabs.length;
      }
      if (!(event.key in keys)) return;
      event.preventDefault();
      select(keys[event.key]);
      tabs[active].focus();
    });
  });
  function selectFromUrl() {
    const name = new URLSearchParams(location.search).get('demo');
    select(Math.max(0, demos.indexOf(name)), false);
  }
  selectFromUrl();
  window.addEventListener('popstate', selectFromUrl);

  // Load the real recordings when visible. Static screenshots stay available for close reading.
  if ('IntersectionObserver' in window) {
    const observer = new IntersectionObserver(([entry]) => {
      inView = entry.isIntersecting;
      showMedia();
    });
    observer.observe(slot);
  } else {
    inView = true;
    showMedia();
  }

  reduced.addEventListener('change', () => { play = !reduced.matches; showMedia(); });
  screen.querySelector('.switch').addEventListener('click', () => {
    play = !play;
    showMedia();
  });
  const enlarge = screen.querySelector('.expand');
  enlarge.addEventListener('click', () => {
    slot.style.height = slot.offsetHeight + 'px';
    dialog.append(screen);
    dialog.showModal();
    screen.querySelector('.dismiss').focus();
  });
  screen.querySelector('.dismiss').addEventListener('click', () => dialog.close());
  dialog.addEventListener('click', event => {
    if (event.target === dialog) dialog.close();
  });
  dialog.addEventListener('close', () => {
    slot.append(screen);
    slot.style.removeProperty('height');
    enlarge.focus({ preventScroll: true });
    showMedia();
  });

  const status = document.querySelector('.command [role=status]');
  let clearStatus;
  document.querySelector('.copy').addEventListener('click', async () => {
    const code = document.querySelector('.command code');
    try {
      await navigator.clipboard.writeText(code.textContent);
      status.textContent = zh ? '已复制' : 'Copied';
    } catch {
      const selection = window.getSelection();
      selection.selectAllChildren(code);
      status.textContent = zh ? '已选中，请手动复制' : 'Text selected. Copy manually.';
    }
    clearTimeout(clearStatus);
    clearStatus = setTimeout(() => { status.textContent = ''; }, 2200);
  });
  root.classList.add('ready');
})();
