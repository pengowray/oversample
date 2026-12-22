// Charts of the picture-in-picture boxes, drawn with Apache ECharts. The
// loader and the colours are live-explorer.js's.
//
// Called from src/components/pip/:
//   oversamplePipCharts.spectrum(el, json)
//   oversamplePipCharts.formants(el, json)
//   oversamplePipCharts.dispose(el)
// `json` for the spectrum: { now: [[kHz, dB]...], recent: [[kHz, dB]...],
//   names: [of recent, of now], khz: [lowest, highest],
//   db: [lowest, highest] }
// `json` for the formants: { now: [F1, F2] or null, trail: [[F1, F2]...]
//   oldest first, f1: highest F1 shown, f2: highest F2 shown }, all in Hz.
(function () {
  const C = () => window.oversampleCharts;

  // Sets everything the first time, then only what changes, so the readout
  // under the pointer stays while the sound goes on.
  async function show(el, make, change) {
    await C().loadEcharts();
    // The box can be closed while ECharts loads.
    if (!el.isConnected) return;
    const chart = C().chartFor(el);
    if (!el.__made) {
      el.__made = true;
      chart.setOption(make());
    }
    chart.setOption(change);
  }

  function axis(name) {
    const { axisText, GRID } = C();
    return {
      type: 'value',
      name,
      nameTextStyle: axisText,
      axisLabel: { ...axisText, hideOverlap: true, formatter: (v) => String(v).replace('-', '\u2212') },
      splitLine: { lineStyle: { color: GRID } },
      // Not at 0 dB, where the axis's name would go too.
      axisLine: { show: false, onZero: false },
      axisTick: { show: false },
    };
  }

  const spectrumBase = () => {
    const { INK, HIT, TOOLTIP, axisText } = C();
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
      grid: { left: 32, right: 12, top: 22, bottom: 20 },
      legend: {
        top: 0,
        right: 6,
        itemWidth: 14,
        itemHeight: 2,
        icon: 'rect',
        textStyle: axisText,
        selectedMode: false,
      },
      tooltip: {
        ...TOOLTIP,
        trigger: 'axis',
        axisPointer: { lineStyle: { color: '#777' } },
        formatter: (ps) =>
          `${ps[0].value[0].toFixed(1)} kHz<br>` +
          ps.map((p) => `${p.seriesName}: ${p.value[1].toFixed(0)} dB`).join('<br>'),
      },
      // No label at the end: it can be close to the one before (180 and 192).
      xAxis: { ...axis('kHz'), axisLabel: { ...axisText, hideOverlap: true, showMaxLabel: false }, nameLocation: 'start', nameGap: 8, nameTextStyle: { ...axisText, verticalAlign: 'top', padding: [7, 0, 0, 0] } },
      yAxis: { ...axis('dB'), nameGap: 6, nameTextStyle: { ...axisText, align: 'right' } },
      // The fainter line first, so the present one is drawn over it.
      series: [line('recent', '#7d7d7d', 1), line('now', HIT, 1.6)],
      color: ['#7d7d7d', HIT, INK],
    };
  };

  // As vowels are charted: F1 downwards and F2 to the left.
  const formantsBase = () => {
    const { HIT, TOOLTIP, axisText } = C();
    const mid = { nameLocation: 'middle', nameTextStyle: axisText };
    return {
      animation: false,
      grid: { left: 44, right: 10, top: 8, bottom: 35 },
      tooltip: {
        ...TOOLTIP,
        trigger: 'item',
        formatter: (p) => `F1 ${Math.round(p.value[1])} Hz<br>F2 ${Math.round(p.value[0])} Hz`,
      },
      xAxis: { ...axis('F2 (Hz)'), ...mid, nameGap: 21, inverse: true, min: 0 },
      yAxis: { ...axis('F1 (Hz)'), ...mid, nameGap: 32, inverse: true, min: 0 },
      series: [
        { type: 'line', symbolSize: 3, itemStyle: { color: '#7d7d7d' }, lineStyle: { color: '#7d7d7d', width: 1 } },
        { type: 'scatter', symbolSize: 13, itemStyle: { color: HIT, borderColor: '#fff', borderWidth: 2 }, z: 3 },
      ],
    };
  };

  window.oversamplePipCharts = {
    formants(el, json) {
      const d = JSON.parse(json);
      const at = ([f1, f2]) => [f2, f1];
      return show(el, formantsBase, {
        xAxis: { max: d.f2 },
        yAxis: { max: d.f1 },
        series: [{ data: d.trail.map(at) }, { data: d.now ? [at(d.now)] : [] }],
      });
    },
    spectrum(el, json) {
      const d = JSON.parse(json);
      const [low, high] = d.db;
      const step = high - low > 60 ? 20 : 10;
      return show(el, spectrumBase, {
        xAxis: { min: d.khz[0], max: d.khz[1] },
        yAxis: {
          min: low,
          max: high,
          interval: step,
          // The steps count from the bottom. A top between two steps is too
          // close to the label below it.
          axisLabel: { showMinLabel: true, showMaxLabel: (high - low) % step === 0 },
        },
        series: [
          { id: 'recent', name: d.names[0], data: d.recent },
          { id: 'now', name: d.names[1], data: d.now },
        ],
      });
    },
    dispose(el) {
      if (el.__resize) el.__resize.disconnect();
      const chart = window.echarts && window.echarts.getInstanceByDom(el);
      if (chart) chart.dispose();
      el.__made = false;
    },
  };
})();
