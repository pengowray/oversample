// Charts of the picture-in-picture boxes, drawn with Apache ECharts. The
// loader and the colours are live-explorer.js's.
//
// Called from src/components/pip/:
//   oversamplePipCharts.spectrum(el, json)
//   oversamplePipCharts.formants(el, json)
//   oversamplePipCharts.picture(el, ratio): the chart as a canvas, for a video
//   oversamplePipCharts.dispose(el)
// `json` for the spectrum: { now: [[kHz, dB]...], recent: [[kHz, dB]...],
//   names: [of recent, of now], khz: [lowest, highest],
//   db: [lowest, highest] }
// `json` for the formants: { now: [F1, F2] or null, trail: [[F1, F2]...]
//   oldest first, path: [[[F1, F2]...]...] or null (the vowels of the last
//   second, oldest first), names: [[vowel, F1, F2]...] or null, f1: highest F1
//   shown, f2: highest F2 shown }, all in Hz.
(function () {
  const C = () => window.oversampleCharts;

  // Lower than this, a chart has the compact layout: in the phone's strip.
  const LOW_PX = 110;
  // From this height on, in a box that fills the window or the screen, text and the space for
  // it are larger.
  const HIGH_PX = 480;
  const LARGER = 1.35;
  const SIZES = new Set(['fontSize', 'lineHeight', 'margin', 'nameGap', 'left', 'right', 'top', 'bottom', 'itemWidth', 'itemGap', 'symbolSize']);
  const larger = (o) => Array.isArray(o) ? o.map(larger)
    : o && typeof o === 'object' && Object.getPrototypeOf(o) === Object.prototype
      ? Object.fromEntries(Object.entries(o).map(([k, v]) => [k, k === 'data' ? v : SIZES.has(k) && typeof v === 'number' ? v * LARGER : larger(v)]))
      : o;
  const layoutOf = (el) => el.clientHeight < LOW_PX ? 'compact' : el.clientHeight < HIGH_PX ? 'usual' : 'large';

  // Sets everything the first time and when the layout changes, then only
  // what changes, so the readout under the pointer stays while the sound goes
  // on. `make` and `change` get whether the layout is compact.
  async function show(el, make, change) {
    await C().loadEcharts();
    // The box can be closed while ECharts loads.
    if (!el.isConnected) return;
    const chart = C().chartFor(el);
    el.__draw = () => {
      const layout = layoutOf(el);
      const compact = layout === 'compact';
      if (el.__drawnAs !== layout) {
        el.__drawnAs = layout;
        chart.setOption(layout === 'large' ? larger(make(false)) : make(compact), true);
      }
      chart.setOption(change(compact));
    };
    el.__draw();
    if (!el.__layout) {
      // A finger leaves the readout on the chart, where it covers the lines:
      // gone at once when the touch became a scroll, after 2 s for a tap.
      let timer;
      let scrolled = false;
      const hide = () => {
        if (chart.isDisposed()) return;
        chart.dispatchAction({ type: 'hideTip' });
        chart.dispatchAction({ type: 'updateAxisPointer', currTrigger: 'leave' });
      };
      el.addEventListener('touchstart', () => {
        clearTimeout(timer);
        scrolled = false;
      }, { passive: true });
      el.addEventListener('pointercancel', () => {
        scrolled = true;
      });
      for (const end of ['touchend', 'touchcancel']) {
        el.addEventListener(end, () => {
          timer = setTimeout(hide, scrolled ? 0 : 2000);
        });
      }
      el.__layout = new ResizeObserver(() => {
        if (el.clientHeight && el.__drawnAs !== layoutOf(el)) el.__draw();
      });
      el.__layout.observe(el);
    }
  }

  // Compact: a small readout, in the upper corner away from the finger.
  const tooltip = (compact) => ({
    ...C().TOOLTIP,
    ...(compact && {
      padding: [2, 5],
      textStyle: { ...C().TOOLTIP.textStyle, fontSize: 10, lineHeight: 12 },
      position: ([x], _p, _el, _rect, size) => ({ top: 0, [x < size.viewSize[0] / 2 ? 'right' : 'left']: 0 }),
    }),
  });

  const minus = (text) => String(text).replace('-', '\u2212');

  function axis(name, compact) {
    const { axisText, GRID } = C();
    return {
      type: 'value',
      name,
      nameTextStyle: axisText,
      axisLabel: { ...axisText, margin: compact ? 4 : 8, hideOverlap: true, formatter: minus },
      splitLine: { lineStyle: { color: GRID } },
      // Not at 0 dB, where the axis's name would go too.
      axisLine: { show: false, onZero: false },
      axisTick: { show: false },
    };
  }

  const spectrumBase = (compact) => {
    const { INK, HIT, axisText } = C();
    const line = (id, color, width) => ({
      id,
      type: 'line',
      showSymbol: false,
      silent: true,
      lineStyle: { color, width },
      itemStyle: { color },
      emphasis: { disabled: true },
    });
    return {
      animation: false,
      grid: compact ? { left: 28, right: 6, top: 17, bottom: 15 } : { left: 32, right: 12, top: 22, bottom: 20 },
      legend: {
        top: 0,
        right: compact ? 0 : 6,
        // Compact: narrower, to leave room for "dB" on the left.
        itemWidth: compact ? 8 : 14,
        itemGap: compact ? 5 : 10,
        padding: compact ? 2 : 5,
        itemHeight: 2,
        icon: 'rect',
        textStyle: axisText,
        selectedMode: false,
      },
      tooltip: {
        ...tooltip(compact),
        trigger: 'axis',
        axisPointer: { lineStyle: { color: '#777' } },
        formatter: (ps) =>
          `${ps[0].value[0].toFixed(1)} kHz<br>` +
          ps.map((p) => `${p.seriesName}: ${minus(p.value[1].toFixed(0))} dB`).join('<br>'),
      },
      // No label at the end: it can be close to the one before (180 and 192).
      xAxis: { ...axis('kHz'), axisLabel: { ...axisText, margin: compact ? 4 : 8, hideOverlap: true, showMaxLabel: false }, nameLocation: 'start', nameGap: 8, nameTextStyle: { ...axisText, verticalAlign: 'top', padding: [compact ? 3 : 7, 0, 0, 0] } },
      yAxis: { ...axis('dB', compact), nameGap: compact ? 5 : 6, nameTextStyle: { ...axisText, align: 'right' } },
      // The fainter line first, so the present one is drawn over it.
      series: [line('recent', '#7d7d7d', 1), line('now', HIT, 1.6)],
      color: ['#7d7d7d', HIT, INK],
    };
  };

  const VOWEL = '#f0b429';
  const tens = (hz) => Math.round(hz / 10) * 10;

  // The lines with a gap between each two. The older a place is, the fainter.
  function pathThrough(lines, at) {
    const n = lines.reduce((sum, l) => sum + l.length, 0);
    let i = 0;
    return lines.flatMap((line) => [
      ...line.map((p) => ({ value: at(p), itemStyle: { opacity: 0.25 + (0.75 * ++i) / n } })),
      ['-', '-'],
    ]);
  }

  // As vowels are charted: F1 downwards and F2 to the left.
  const formantsBase = (compact) => {
    const { HIT, axisText } = C();
    const mid = { nameLocation: 'middle', nameTextStyle: axisText };
    // Compact: each name at the end of its axis, in the row or column of the
    // labels.
    const x = compact
      ? { nameLocation: 'end', nameGap: 4, nameTextStyle: { ...axisText, verticalAlign: 'top', padding: [4, 0, 0, 0] } }
      : { ...mid, nameGap: 21 };
    const y = compact
      ? { nameLocation: 'start', nameGap: 7, nameTextStyle: { ...axisText, align: 'right' } }
      : { ...mid, nameGap: 32 };
    return {
      animation: false,
      grid: compact ? { left: 36, right: 8, top: 18, bottom: 15 } : { left: 44, right: 10, top: 8, bottom: 35 },
      tooltip: {
        ...tooltip(compact),
        trigger: 'item',
        formatter: (p) =>
          p.seriesId === 'path'
            ? `Vowel heard by the speech model<br>F1 about ${tens(p.value[1])} Hz<br>F2 about ${tens(p.value[0])} Hz`
            : `F1 ${Math.round(p.value[1])} Hz<br>F2 ${Math.round(p.value[0])} Hz`,
      },
      xAxis: { ...axis(compact ? 'F2, Hz' : 'F2 (Hz)', compact), ...x, inverse: true, min: 0 },
      yAxis: { ...axis(compact ? 'F1, Hz' : 'F1 (Hz)', compact), ...y, inverse: true, min: 0, splitNumber: compact ? 2 : 5 },
      series: [
        {
          id: 'names',
          type: 'scatter',
          symbolSize: 0,
          silent: true,
          z: 1,
          label: { show: true, position: 'inside', formatter: (p) => p.value[2], color: '#9a9a9a', fontSize: compact ? 9 : 11 },
        },
        // The colour of vowels in the pitch strip.
        { id: 'path', type: 'line', symbol: 'circle', symbolSize: 4, itemStyle: { color: VOWEL }, lineStyle: { color: VOWEL, width: 2 }, z: 2 },
        { id: 'trail', type: 'line', symbolSize: 3, itemStyle: { color: '#7d7d7d' }, lineStyle: { color: '#7d7d7d', width: 1 } },
        { id: 'now', type: 'scatter', symbolSize: 13, itemStyle: { color: HIT, borderColor: '#fff', borderWidth: 2 }, z: 3 },
      ],
    };
  };

  window.oversamplePipCharts = {
    formants(el, json) {
      const d = JSON.parse(json);
      const at = ([f1, f2]) => [f2, f1];
      return show(el, formantsBase, (compact) => ({
        xAxis: { max: d.f2 },
        yAxis: { max: d.f1 },
        series: [
          // A low chart has no room for eh and aw below ee and oo.
          { id: 'names', data: (d.names || []).filter(([name]) => !compact || !/eh|aw/.test(name)).map(([name, ...hz]) => [...at(hz), name]) },
          { id: 'path', data: pathThrough(d.path || [], at) },
          { id: 'trail', data: d.trail.map(at) },
          { id: 'now', data: d.now ? [at(d.now)] : [] },
        ],
      }));
    },
    spectrum(el, json) {
      const d = JSON.parse(json);
      const [low, high] = d.db;
      return show(el, spectrumBase, (compact) => {
        const step = (high - low > 60 ? 20 : 10) * (compact ? 2 : 1);
        return {
          xAxis: { min: d.khz[0], max: d.khz[1] },
          yAxis: {
            min: low,
            max: high,
            interval: step,
            // The steps count from the bottom. A top between two steps is too
            // close to the label below it. Compact: "kHz" is where the lowest
            // one would be.
            axisLabel: { showMinLabel: !compact, showMaxLabel: (high - low) % step === 0 },
          },
          series: [
            { id: 'recent', name: d.names[0], data: d.recent },
            { id: 'now', name: d.names[1], data: d.now },
          ],
        };
      });
    },
    // Call after the promise of `spectrum` or `formants`. `ratio`: canvas
    // pixels for each CSS px.
    picture(el, ratio) {
      const chart = window.echarts && window.echarts.getInstanceByDom(el);
      if (!chart || !el.__draw) return null;
      // The observers that follow a new size run later.
      if (chart.getWidth() !== el.clientWidth || chart.getHeight() !== el.clientHeight) {
        chart.resize();
        el.__draw();
      }
      return chart.renderToCanvas({ pixelRatio: ratio });
    },
    dispose(el) {
      if (el.__resize) el.__resize.disconnect();
      if (el.__layout) el.__layout.disconnect();
      const chart = window.echarts && window.echarts.getInstanceByDom(el);
      if (chart) chart.dispose();
      el.__layout = el.__draw = el.__drawnAs = undefined;
    },
  };
})();
