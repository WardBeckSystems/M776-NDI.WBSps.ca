/*! Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca). */
/**
 * The face of the M776 NDI bucket (MOIP → NDI): four transmitters and four receivers, one module each.
 *
 * Why: the user asked for NDI in the MOIP (user, 2026-12-12: "in the MOIP i would like to use the NDI SDK to
 * transmit and recieve NDI"). This file draws the modules and sends the user's clicks. ndi.ts holds the state.
 * NDI® is a registered trademark of Vizrt NDI AB.
 *
 * NDI SEND (a transmitter):
 * - NAME: yellow. The name of the transmitter on the network ("<THIS MACHINE> (<NAME>)"). Click it to type a name.
 * - INPUT: the MXL flow that it sends (green while it sends). Click it to see the list of flows.
 * - SEND: on = an NDI audio source. The lamp is green while it sends. The screen below shows how many receivers take it.
 *
 * NDI RECEIVE (a receiver):
 * - SOURCE: the NDI source that it takes. Click it to see each source that the finder hears.
 * - RECEIVE: on = it joins the source (audio only). The lamp is green while audio comes.
 * - OUT: its MXL flow, wbs-ndi-rx<n>, for the router and the receivers. The flow is always there (silence until
 *   audio comes). Below it, "<n> SLIP" in red when the receiver slipped (only when n > 0).
 *
 * The meters show the flow's channels on the micro POD-22 bars of the transmitters, in pairs.
 */

import { registerApiHover, type ApiTarget } from '../../src/app/api-hover';
import { dotName, twoLines, setDotAlarm } from '../../src/views/xtm/lib/dot-name';
import { openDotMenu, dotMenuOpenFrom, closeDotMenu, type DotChoice } from '../../src/views/xtm/lib/dot-select';
import { openDotKeyboard } from '../../src/views/xtm/lib/dot-keyboard';
import { racks } from '../../src/audio/engine/racks';
import { Pod22Rack8 } from '../../src/meters/pod22';
import { ndi, type NdiTx, type NdiRx } from './ndi';

/** Escapes text for HTML. Why: names and sources come from the network and go into innerHTML. */
const esc = (v: unknown): string =>
  String(v ?? '').replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }[c]!));
/** The width of each dot-matrix screen, in characters. Why: all screens on the module have the same width. */
const COLS = 8;
/** Gives a name on two rows of a dot-matrix screen. Why: NDI names are long, and one row of 8 is too short. */
const two = (text: string, colour: 'yellow' | 'green' | 'red'): string =>
  `<span class="ndi-two">${twoLines(text, COLS).map((t) => dotName(t || ' ', COLS, '', colour)).join('')}</span>`;
/**
 * Gives the meter's bar slots: one for each channel of the flow (2 until the width is known), in pairs, max. 8.
 *
 * Why: Pod22Rack8 puts one bar into each `[data-meter-ch]` slot.
 */
const bars = (id: string, ch: number): string => {
  const n = Math.max(1, Math.min(8, ch || 2));
  return `<div class="rc-tx-bars ndi-bars" data-ndi-bars="${esc(id)}">${Array.from({ length: Math.ceil(n / 2) }, (_, p) =>
    `<span class="rc-tx-pair">${[2 * p, 2 * p + 1].filter((c) => c < n).map((c) => `<div class="rc-tx-bar" data-meter-ch="${c}"></div>`).join('')}</span>`).join('')}</div>`;
};

/**
 * Gives the HTML of one NDI SEND module.
 *
 * Why: the face draws the rack again from the state at each change. Without a Tap, the module is idle (NO TAP).
 */
function txHtml(t: NdiTx): string {
  const on = ndi.online, rt = ndi.a.runtime.loaded;
  const idle = on ? '' : ' ir-idle';
  const inName = !on ? 'NO TAP' : t.src ? t.src_label || t.src : 'NO INPUT';
  const lampTitle = !t.enable ? 'not sending' : t.sending ? `sending ${t.channels} ch at ${t.rate / 1000} kHz to ${t.connections} receiver${t.connections === 1 ? '' : 's'}` : t.error || 'waiting for its input';
  return `<section class="wbs-mod ir-mod ndi-mod ndi-tx" data-ndi-tx="${t.n}" aria-label="NDI transmitter ${t.n}">
    <div class="wbs-mod-top"><span>WBS</span><i class="wbs-screw"></i><span>M776</span></div>
    <div class="wbs-mod-grp${idle}" data-title="NAME">
      <span class="ndi-screen" data-ndi-name role="button" tabindex="0" title="${esc(`${t.name}: its name on the network, click to type`)}">${two(t.name, 'yellow')}</span>
    </div>
    <div class="wbs-mod-grp${idle}" data-title="INPUT">
      <span class="ndi-screen" data-ndi-src role="button" tabindex="0" title="${esc(t.src ? `${t.src_label || t.src} (${t.src}): click to pick the flow to send` : 'Pick the MXL flow to send')}">${two(inName, t.sending ? 'green' : 'red')}</span>
    </div>
    <div class="wbs-mod-grp${idle}">
      <div class="ndi-row"><i class="ndi-lamp${t.sending ? ' lit' : t.enable && t.error ? ' bad' : ''}" title="${esc(lampTitle)}"></i>
        <button type="button" class="wbs-key${t.enable ? ' active' : ''}" data-ndi-send aria-pressed="${t.enable}"${rt ? '' : ' disabled'} title="${esc(t.enable ? 'Sending as an NDI source: press to stop' : 'Send the input as an NDI audio source')}">SEND</button></div>
    </div>
    <div class="wbs-mod-grp ndi-meter${idle}">${bars(`tx${t.n}`, t.channels)}</div>
    <div class="wbs-mod-grp${idle}" data-title="TAKEN BY" title="NDI receivers taking it">${dotName(t.sending ? `${t.connections} RX` : 'OFF', COLS, '', t.sending && t.connections ? 'green' : 'red')}</div>
    ${rt || !on ? '' : '<div class="wbs-mod-grp ndi-alarm"></div>'}
    <div class="wbs-mod-does">NDI OUT ${t.n}</div>
  </section>`;
}

/**
 * Gives the slip count of a receiver as a red screen line ("<n> SLIP"), or nothing when it has not slipped.
 *
 * Why: a slip is a click in the audio (the buffer went empty or too full). The face shows it only when it happened,
 * so that a good receiver shows nothing more (NDI.WBSps.ca#2).
 */
function slipHtml(r: NdiRx): string {
  if (!(r.slips > 0)) return '';
  const tip = `${r.slips} slips since RECEIVE: the buffer (${r.buffer_ms} ms) went empty or too full, or the writer went back to the clock`;
  return `<span class="ndi-slips" title="${esc(tip)}">${dotName(`${r.slips} SLIP`, COLS, '', 'red')}</span>`;
}

/**
 * Gives the HTML of one NDI RECEIVE module.
 *
 * Why: the face draws the rack again from the state at each change. Without a Tap, the module is idle (NO TAP).
 */
function rxHtml(r: NdiRx): string {
  const on = ndi.online, rt = ndi.a.runtime.loaded;
  const idle = on ? '' : ' ir-idle';
  const srcName = !on ? 'NO TAP' : r.source || 'NO SOURCE';
  const lampTitle = !r.enable ? 'not receiving' : r.receiving ? `${r.channels} ch at ${r.rate / 1000} kHz from ${r.source}` : r.error || `nothing from ${r.source}`;
  return `<section class="wbs-mod ir-mod ndi-mod ndi-rx" data-ndi-rx="${r.n}" aria-label="NDI receiver ${r.n}">
    <div class="wbs-mod-top"><span>WBS</span><i class="wbs-screw"></i><span>M776</span></div>
    <div class="wbs-mod-grp${idle}" data-title="SOURCE">
      <span class="ndi-screen" data-ndi-source role="button" tabindex="0" title="${esc(`${srcName}: click to pick an NDI source`)}">${two(srcName, r.receiving ? 'green' : 'red')}</span>
    </div>
    <div class="wbs-mod-grp${idle}">
      <div class="ndi-row"><i class="ndi-lamp${r.receiving ? ' lit' : r.enable && r.error ? ' bad' : ''}" title="${esc(lampTitle)}"></i>
        <button type="button" class="wbs-key${r.enable ? ' active' : ''}" data-ndi-receive aria-pressed="${r.enable}"${rt ? '' : ' disabled'} title="${esc(r.enable ? 'Receiving: press to let the source go' : 'Join the source (audio only)')}">RECEIVE</button></div>
    </div>
    <div class="wbs-mod-grp ndi-meter${idle}">${bars(`rx${r.n}`, r.channels)}</div>
    <div class="wbs-mod-grp${idle}" data-title="OUT" title="${esc(`${r.flow}: the MXL flow it writes, for the router and the receivers`)}">${dotName(r.label, COLS, '', r.receiving ? 'green' : 'red')}${slipHtml(r)}</div>
    ${rt || !on ? '' : '<div class="wbs-mod-grp ndi-alarm"></div>'}
    <div class="wbs-mod-does">NDI IN ${r.n}</div>
  </section>`;
}

/**
 * The view of the NDI rack: it draws the modules, moves the meters and handles the clicks.
 *
 * Why: the XTM shows this view under MOIP → NDI.
 */
export class NdiView {
  private meters = new Map<string, Pod22Rack8>();

  constructor(private el: HTMLElement) {}

  /**
   * Connects the view to the state, starts the polls while the view shows and draws the rack.
   *
   * Why: the XTM calls this once when it makes the view.
   */
  build(): this {
    ndi.onChange(() => this.render());
    ndi.onLevels(() => this.levels());
    ndi.watch(this.el);
    racks.watch(this.el); // The INPUT list needs the MXL flows.
    this.render();
    this.el.addEventListener('click', (e) => this.click(e));
    this.el.addEventListener('keydown', (e) => { if ((e.key === 'Enter' || e.key === ' ') && (e.target as HTMLElement).matches('[role="button"]')) this.click(e); });
    registerApiHover((el) => this.apiOf(el));
    return this;
  }

  /**
   * Draws all modules again and makes their meters. It does nothing while a dot menu or a dot keyboard is open.
   *
   * Why: a new drawing would close the menu or the keyboard while the user works in it.
   */
  private render(): void {
    if (document.querySelector('.dm-menu, .dm-kbd')) return;
    this.el.innerHTML = `<div class="wbs-bay ir-bay ndi-bay">${ndi.a.tx.map(txHtml).join('')}${ndi.a.rx.map(rxHtml).join('')}</div>`;
    this.meters = new Map([...this.el.querySelectorAll<HTMLElement>('[data-ndi-bars]')].map((h) => [h.dataset.ndiBars!, new Pod22Rack8(h, 8, true)]));
    const rt = ndi.a.runtime;
    this.el.querySelectorAll('.ndi-alarm').forEach((a) => setDotAlarm(a, `NO NDI: ${rt.error || 'the NDI runtime is not installed'}`, COLS));
    this.levels();
  }

  /** Moves the meters to the levels of the last poll. Why: a module that does not send or receive shows no level. */
  private levels(): void {
    const lv = (db: number[]) => (db.length ? { peak: db, rms: db } : null);
    for (const t of ndi.a.tx) this.meters.get(`tx${t.n}`)?.render(t.sending ? lv(t.dbfs) : null);
    for (const r of ndi.a.rx) this.meters.get(`rx${r.n}`)?.render(r.receiving ? lv(r.dbfs) : null);
  }

  /**
   * Handles a click (or Enter / Space) on a module: SEND, RECEIVE, NAME, INPUT or SOURCE.
   *
   * Why: one listener on the rack serves all modules, also after each new drawing.
   */
  private click(e: Event): void {
    const t = e.target as HTMLElement;
    const txEl = t.closest<HTMLElement>('[data-ndi-tx]'), rxEl = t.closest<HTMLElement>('[data-ndi-rx]');
    if (!ndi.online || (!txEl && !rxEl)) return;
    if (txEl) {
      const n = +txEl.dataset.ndiTx!, x = ndi.a.tx[n - 1]!;
      if (t.closest('[data-ndi-send]')) { ndi.set({ tx: { n, enable: !x.enable } }); return; }
      if (t.closest('[data-ndi-name]')) { openDotKeyboard({ title: `NDI SEND ${n} NAME`, value: x.name, max: 32, done: (v) => ndi.set({ tx: { n, name: v } }) }); return; }
      const src = t.closest<HTMLElement>('[data-ndi-src]');
      if (src) {
        e.preventDefault();
        if (dotMenuOpenFrom(src)) { closeDotMenu(); return; }
        // The list has no receiver flows: an NDI source sent out again as NDI makes a loop.
        const choices: DotChoice[] = [{ value: '', label: 'NO INPUT' }, ...racks.flows
          .filter((f) => !f.id.startsWith('wbs-ndi-rx'))
          .map((f) => ({ value: f.id, label: `${f.label || f.id}${f.channels ? ` (${f.channels})` : ''}`, title: `${f.id} · ${f.rate / 1000} kHz` }))];
        openDotMenu(src, choices, x.src, (v) => ndi.set({ tx: { n, src: v, enable: v ? true : x.enable } }), undefined, `NDI SEND ${n} input`);
      }
      return;
    }
    const n = +rxEl!.dataset.ndiRx!, x = ndi.a.rx[n - 1]!;
    if (t.closest('[data-ndi-receive]')) { ndi.set({ rx: { n, enable: !x.enable } }); return; }
    const src = t.closest<HTMLElement>('[data-ndi-source]');
    if (src) {
      e.preventDefault();
      if (dotMenuOpenFrom(src)) { closeDotMenu(); return; }
      const choices: DotChoice[] = [{ value: '', label: 'NO SOURCE' }, ...ndi.a.sources.map((s) => ({ value: s.name, label: s.name, title: s.url }))];
      if (x.source && !ndi.a.sources.some((s) => s.name === x.source)) choices.push({ value: x.source, label: `${x.source} (NOT HEARD)` });
      openDotMenu(src, choices, x.source, (v) => ndi.set({ rx: { n, source: v, enable: !!v } }), undefined, `NDI RECEIVE ${n} source`);
    }
  }

  /**
   * Gives the API call of the control under the pointer (null: not a control of this rack).
   *
   * Why: the API hover shows the user the GET and POST of each control.
   */
  private apiOf(el: Element): ApiTarget | null {
    if (!this.el.contains(el)) return null;
    const h = el as HTMLElement;
    const txEl = h.closest<HTMLElement>('[data-ndi-tx]'), rxEl = h.closest<HTMLElement>('[data-ndi-rx]');
    if (txEl) {
      const n = +txEl.dataset.ndiTx!, x = ndi.a.tx[n - 1]!, i = n - 1;
      const module = `NDI SEND ${n}`, does = 'An MXL flow out as an NDI audio source';
      if (h.dataset?.ndiSend !== undefined) return { module, does, control: 'SEND', value: String(x.enable), range: 'true | false', method: 'POST', path: '/api/ndi', body: { tx: { n, enable: !x.enable } }, read: `/api/ndi → .tx[${i}].enable` };
      if (h.dataset?.ndiSrc !== undefined) return { module, does, control: 'INPUT', value: x.src || 'nothing', range: 'an MXL flow id; "" nothing', method: 'POST', path: '/api/ndi', body: { tx: { n, src: x.src || '<flow id>' } }, read: `/api/ndi → .tx[${i}].src` };
      if (h.dataset?.ndiName !== undefined) return { module, does, control: 'NAME', value: x.name, range: 'up to 32 characters', method: 'POST', path: '/api/ndi', body: { tx: { n, name: x.name } }, read: `/api/ndi → .tx[${i}].name` };
    }
    if (rxEl) {
      const n = +rxEl.dataset.ndiRx!, x = ndi.a.rx[n - 1]!, i = n - 1;
      const module = `NDI RECEIVE ${n}`, does = `An NDI source into the MXL pool as ${x.flow}`;
      if (h.dataset?.ndiReceive !== undefined) return { module, does, control: 'RECEIVE', value: String(x.enable), range: 'true | false', method: 'POST', path: '/api/ndi', body: { rx: { n, enable: !x.enable } }, read: `/api/ndi → .rx[${i}].enable` };
      if (h.dataset?.ndiSource !== undefined) return { module, does, control: 'SOURCE', value: x.source || 'nothing', range: 'an NDI source name (.sources)', method: 'POST', path: '/api/ndi', body: { rx: { n, source: x.source || '<NDI source>' } }, read: `/api/ndi → .rx[${i}].source` };
    }
    return null;
  }
}
