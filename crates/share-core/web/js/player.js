// player.js - audio/video player with resume, speed, PiP and playlist.
window.SN = window.SN || {};

SN.player = (function () {
  const RATES = [0.5, 0.75, 1, 1.25, 1.5, 2];

  function positionKey(entry) {
    return 'pos:' + (SN.state.root() || {}).id + ':' + entry.path;
  }

  function savedPosition(entry) {
    const value = SN.store.get(positionKey(entry), 0);
    return typeof value === 'number' && value > 5 ? value : 0;
  }

  function mount(container, entry, playlist, index, subtitles) {
    const items = (playlist || [entry]).filter((item) => item.kind === 'file' && item.playable);
    const isAudio = entry.preview === 'audio';
    const src = SN.api.rawUrl((SN.state.root() || {}).id, entry.path, false);
    const mediaTag = isAudio
      ? '<audio class="media" preload="metadata"></audio>'
      : '<video class="media" playsinline preload="metadata"></video>';

    container.innerHTML =
      '<div class="player ' + (isAudio ? 'audio' : 'video') + '">' +
        (isAudio
          ? '<div class="audio-art"><div class="audio-bars"><span></span><span></span><span></span><span></span></div><strong>' + SN.escape(entry.name) + '</strong></div>'
          : '') +
        '<div class="media-wrap">' + mediaTag + '</div>' +
        '<div class="player-error hidden"><span class="ico"></span><p class="player-error-text"></p>' +
          '<a class="ghost-btn error-download" href="#">' + SN.t('action.download') + '</a></div>' +
        '<div class="player-controls">' +
          '<div class="seek-row">' +
            '<span class="time now">0:00</span>' +
            '<input class="seek" type="range" min="0" max="1000" value="0" aria-label="seek">' +
            '<span class="time total">0:00</span>' +
          '</div>' +
          '<div class="buttons-row">' +
            '<button class="icon-btn" data-act="prev" title="' + SN.escape(SN.t('player.prev')) + '">' + SN.icon('chevronRight') + '</button>' +
            '<button class="icon-btn play-btn" data-act="play" title="' + SN.escape(SN.t('player.play')) + '">' + SN.icon('play') + '</button>' +
            '<button class="icon-btn" data-act="next" title="' + SN.escape(SN.t('player.next')) + '">' + SN.icon('chevronLeft') + '</button>' +
            '<button class="icon-btn" data-act="mute">' + SN.icon('volume') + '</button>' +
            '<span class="spacer"></span>' +
            '<button class="chip-btn" data-act="speed">1×</button>' +
            '<button class="icon-btn" data-act="loop">' + SN.icon('loop') + '</button>' +
            '<button class="icon-btn" data-act="pip">' + SN.icon('pip') + '</button>' +
            '<button class="icon-btn" data-act="fullscreen">' + SN.icon('fullscreen') + '</button>' +
            '<a class="icon-btn" data-act="download" href="' + SN.escape(SN.api.rawUrl((SN.state.root() || {}).id, entry.path, true)) + '" download>' + SN.icon('download') + '</a>' +
          '</div>' +
        '</div>' +
      '</div>';

    const media = container.querySelector('.media');
    if (subtitles && !isAudio) {
      const track = document.createElement('track');
      track.kind = 'subtitles';
      track.label = 'VTT';
      track.srclang = 'und';
      track.default = true;
      track.src = subtitles;
      media.appendChild(track);
    }
    const seek = container.querySelector('.seek');
    const now = container.querySelector('.time.now');
    const total = container.querySelector('.time.total');
    const playBtn = container.querySelector('.play-btn');
    const muteBtn = container.querySelector('[data-act="mute"]');
    const speedBtn = container.querySelector('[data-act="speed"]');
    const loopBtn = container.querySelector('[data-act="loop"]');
    const errorBox = container.querySelector('.player-error');
    const errorText = container.querySelector('.player-error-text');
    const errorDownload = container.querySelector('.error-download');
    errorDownload.href = SN.api.rawUrl((SN.state.root() || {}).id, entry.path, true);

    let rateIndex = 2;
    let current = index >= 0 ? index : 0;
    let seeking = false;
    let saveTimer = 0;

    media.src = src;
    media.volume = SN.store.get('volume', 1);
    media.muted = media.volume === 0;
    muteBtn.innerHTML = SN.icon(media.muted || media.volume === 0 ? 'mute' : 'volume');

    function updateSeek() {
      const duration = media.duration || 0;
      const played = duration ? media.currentTime / duration : 0;
      let buffered = 0;
      if (media.buffered && media.buffered.length && duration) {
        buffered = media.buffered.end(media.buffered.length - 1) / duration;
      }
      if (!seeking) seek.value = String(Math.round(played * 1000));
      const playedPct = played * 100;
      const bufferedPct = Math.max(buffered * 100, playedPct);
      const direction = document.documentElement.dir === 'rtl' ? 'to left' : 'to right';
      seek.style.background =
        'linear-gradient(' + direction + ', var(--accent) ' + playedPct + '%, ' +
        'var(--track-buffered) ' + playedPct + '%, var(--track-buffered) ' + bufferedPct + '%, ' +
        'var(--track) ' + bufferedPct + '%, var(--track) 100%)';
      now.textContent = SN.duration(media.currentTime);
      total.textContent = SN.duration(duration);
    }

    function togglePlay() {
      if (media.paused) media.play().catch(() => {});
      else media.pause();
    }

    function setPlayIcon() {
      playBtn.innerHTML = SN.icon(media.paused ? 'play' : 'pause');
      container.querySelector('.audio-art')?.classList.toggle('playing', !media.paused);
    }

    function savePosition() {
      if (!media.duration || media.currentTime < 5 || media.currentTime > media.duration - 10) {
        SN.store.remove(positionKey(entry));
      } else {
        SN.store.set(positionKey(entry), Math.round(media.currentTime));
      }
    }

    function move(step) {
      if (!items.length) return;
      const next = (current + step + items.length) % items.length;
      open(items[next]);
    }

    function open(nextEntry) {
      savePosition();
      current = items.indexOf(nextEntry);
      if (current < 0) current = 0;
      entry = nextEntry;
      media.src = SN.api.rawUrl((SN.state.root() || {}).id, entry.path, false);
      errorDownload.href = SN.api.rawUrl((SN.state.root() || {}).id, entry.path, true);
      container.querySelector('.audio-art strong') &&
        (container.querySelector('.audio-art strong').textContent = entry.name);
      if (SN.viewer && SN.viewer.updateHeader) SN.viewer.updateHeader(entry);
      media.play().catch(() => {});
    }

    media.addEventListener('loadedmetadata', () => {
      updateSeek();
      const resume = savedPosition(entry);
      if (resume && resume < media.duration - 5) {
        media.currentTime = resume;
        SN.toast(SN.t('player.resume') + ' ' + SN.duration(resume));
      }
    });
    media.addEventListener('timeupdate', () => {
      updateSeek();
      if (Date.now() - saveTimer > 5000) {
        saveTimer = Date.now();
        savePosition();
      }
    });
    media.addEventListener('progress', updateSeek);
    media.addEventListener('play', setPlayIcon);
    media.addEventListener('pause', () => { setPlayIcon(); savePosition(); });
    media.addEventListener('ended', () => {
      SN.store.remove(positionKey(entry));
      if (media.loop) return;
      if (items.length > 1) move(1);
      else setPlayIcon();
    });
    media.addEventListener('error', () => {
      errorBox.classList.remove('hidden');
      const mime = entry.mime || '';
      errorText.textContent =
        SN.t('viewer.unsupported') + (mime ? ' (' + mime + ')' : '');
    });

    seek.addEventListener('input', () => {
      seeking = true;
      if (media.duration) now.textContent = SN.duration((seek.value / 1000) * media.duration);
    });
    seek.addEventListener('change', () => {
      if (media.duration) media.currentTime = (seek.value / 1000) * media.duration;
      seeking = false;
    });

    container.querySelectorAll('[data-act]').forEach((button) => {
      button.addEventListener('click', (event) => {
        if (button.tagName === 'A') return;
        event.preventDefault();
        const act = button.dataset.act;
        if (act === 'play') togglePlay();
        else if (act === 'prev') move(-1);
        else if (act === 'next') move(1);
        else if (act === 'mute') {
          media.muted = !media.muted;
          muteBtn.innerHTML = SN.icon(media.muted || media.volume === 0 ? 'mute' : 'volume');
        } else if (act === 'speed') {
          rateIndex = (rateIndex + 1) % RATES.length;
          media.playbackRate = RATES[rateIndex];
          speedBtn.textContent = RATES[rateIndex] + '×';
        } else if (act === 'loop') {
          media.loop = !media.loop;
          loopBtn.classList.toggle('active', media.loop);
        } else if (act === 'pip') {
          if (document.pictureInPictureElement) document.exitPictureInPicture().catch(() => {});
          else if (media.requestPictureInPicture) media.requestPictureInPicture().catch(() => {});
        } else if (act === 'fullscreen') {
          if (document.fullscreenElement) document.exitFullscreen().catch(() => {});
          else container.querySelector('.player').requestFullscreen().catch(() => {});
        }
      });
    });

    media.addEventListener('volumechange', () => {
      SN.store.set('volume', media.muted ? 0 : media.volume);
    });

    function onKey(event) {
      if (event.target && /INPUT|TEXTAREA|SELECT/.test(event.target.tagName)) return;
      if (SN.$('#viewer').classList.contains('hidden')) return;
      switch (event.key) {
        case ' ': event.preventDefault(); togglePlay(); break;
        case 'ArrowLeft': media.currentTime = Math.max(0, media.currentTime - 5); break;
        case 'ArrowRight': media.currentTime = Math.min(media.duration || 0, media.currentTime + 5); break;
        case 'ArrowUp': event.preventDefault(); media.volume = Math.min(1, media.volume + 0.1); break;
        case 'ArrowDown': event.preventDefault(); media.volume = Math.max(0, media.volume - 0.1); break;
        case 'm': media.muted = !media.muted; break;
        default: return;
      }
    }
    document.addEventListener('keydown', onKey);

    updateSeek();
    playBtn.innerHTML = SN.icon('play');

    return {
      destroy() {
        savePosition();
        document.removeEventListener('keydown', onKey);
        media.pause();
        media.removeAttribute('src');
        media.load();
      },
      play() { media.play().catch(() => {}); },
    };
  }

  return { mount };
})();
