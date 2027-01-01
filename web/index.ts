/*! Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca). */
/**
 * The face of the M776 NDI (Network Device Interface) bucket (MOIP (Media over Internet Protocol) → NDI): four
 * transmitters and four receivers, one module each.
 *
 * Why: the user asked for NDI in the MOIP (user, 2026-12-12: "in the MOIP i would like to use the NDI SDK to
 * transmit and recieve NDI", the NDI SDK (Software Development Kit)). This file draws the modules and sends
 * the user's clicks. ndi.ts holds the state.
 * NDI® is a registered trademark of Vizrt NDI AB.
 *
 * NDI OUT (a transmitter):
 * - NAME: yellow. The name of the transmitter on the network ("<THIS MACHINE> (<NAME>)"). Click it to type a name.
 * - INPUT: the MXL (Media eXchange Layer) flow that it sends (green while it sends). Click it to see the list of flows.
 * - SEND: on = an NDI audio source. The lamp is green while it sends. The screen below shows how many receivers take it.
 *
 * NDI IN (a receiver):
 * - SOURCE: the NDI source that it takes. Click it to see each source that the finder hears.
 * - RECEIVE: on = it joins the source (audio only). The lamp is green while audio comes.
 * - VIDEO: on = an outside gateway takes the video of the same source into an MXL video flow while RECEIVE is on
 *   (WardBeckSystems/XTM.WBSps.ca#278). The video lamp is green while pictures come. The screen below shows the height
 *   of the picture, or why there is none; click it to type the gateway's address.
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
import { heldPick, pickWindow } from '../../src/modules/flow-options';
import { Pod22Rack8 } from '../../src/meters/pod22';
import { ndi, type NdiTransmitter, type NdiReceiver } from './ndi';
import { escapeMarkup } from '../../src/core/escape-markup';
import { tapOrHold } from '../../src/core/tap-or-hold';
import { heldTestKey } from '../../src/core/held-test';

/** The width of each dot-matrix screen, in characters. Why: all screens on the module have the same width. */
const COLUMNS = 8;
/** Gives a name on two rows of a dot-matrix screen. Why: NDI names are long, and one row of 8 is too short. */
const two = (text: string, colour: 'yellow' | 'green' | 'red'): string =>
  `<span class="ndi-two">${twoLines(text, COLUMNS).map((line) => dotName(line || ' ', COLUMNS, '', colour)).join('')}</span>`;
/**
 * Gives the meter's bar slots: one for each channel of the flow (2 until the width is known), in pairs, at most 8.
 *
 * Why: Pod22Rack8 puts one bar into each `[data-meter-ch]` slot.
 */
const bars = (id: string, channels: number): string => {
  const barCount = Math.max(1, Math.min(8, channels || 2));
  return `<div class="rc-tx-bars ndi-bars" data-ndi-bars="${escapeMarkup(id)}">${Array.from({ length: Math.ceil(barCount / 2) }, (_, pair) =>
    `<span class="rc-tx-pair">${[2 * pair, 2 * pair + 1].filter((channel) => channel < barCount).map((channel) => `<div class="rc-tx-bar" data-meter-ch="${channel}"></div>`).join('')}</span>`).join('')}</div>`;
};

/**
 * Gives the HTML (HyperText Markup Language) of one NDI OUT module.
 *
 * Why: the face draws the rack again from the state at each change. Without a Tap, the module is idle (NO TAP).
 */
function transmitterHtml(transmitter: NdiTransmitter): string {
  const on = ndi.online, runtimeLoaded = ndi.rack.runtime.loaded;
  const idle = on ? '' : ' ir-idle';
  // A flow that is gone stays picked: its name and GONE, never its id (src/modules/flow-options.ts, XTM (Ward-Beck XTM console) issue 444).
  const picked = pickWindow(transmitter.src, transmitter.src_label, COLUMNS, 2);
  const inName = !on ? 'NO TAP' : transmitter.src ? picked.text : 'NO INPUT';
  const lampTitle = !transmitter.enable ? 'not sending' : transmitter.sending ? `sending ${transmitter.channels} ch at ${transmitter.rate / 1000} kHz to ${transmitter.connections} receiver${transmitter.connections === 1 ? '' : 's'}` : transmitter.error || 'waiting for its input';
  return `<section class="wbs-mod ir-mod ndi-mod ndi-tx" data-ndi-tx="${transmitter.n}" aria-label="NDI transmitter ${transmitter.n}">
    <div class="wbs-mod-top"><span>WBS</span><i class="wbs-screw"></i><span>M776</span></div>
    <div class="wbs-mod-grp${idle}" data-title="NAME">
      <span class="ndi-screen" data-ndi-name role="button" tabindex="0" title="${escapeMarkup(`${transmitter.name}: its name on the network, click to type`)}">${two(transmitter.name, 'yellow')}</span>
    </div>
    <div class="wbs-mod-grp${idle}" data-title="INPUT">
      <span class="ndi-screen" data-ndi-src data-flow-pick="${escapeMarkup(transmitter.src)}" role="button" tabindex="0" title="${escapeMarkup(transmitter.src ? `${picked.title}: click to pick the flow to send` : 'Pick the MXL flow to send')}">${two(inName, transmitter.sending ? 'green' : 'red')}</span>
    </div>
    <div class="wbs-mod-grp${idle}">
      <div class="ndi-row"><i class="ndi-lamp${transmitter.sending ? ' lit' : transmitter.enable && transmitter.error ? ' bad' : ''}" title="${escapeMarkup(lampTitle)}"></i>
        <button type="button" class="wbs-key${transmitter.enable ? ' active' : ''}" data-ndi-send aria-pressed="${transmitter.enable}"${runtimeLoaded ? '' : ' disabled'} title="${escapeMarkup(transmitter.enable ? 'Sending as an NDI source: press to stop' : 'Send the input as an NDI audio source')}">SEND</button></div>
    </div>
    <div class="wbs-mod-grp ndi-meter${idle}">${bars(`tx${transmitter.n}`, transmitter.channels)}</div>
    <div class="wbs-mod-grp${idle}" data-title="TAKEN BY" title="NDI receivers taking it">${dotName(transmitter.sending ? `${transmitter.connections} RX` : 'OFF', COLUMNS, '', transmitter.sending && transmitter.connections ? 'green' : 'red')}</div>
    ${runtimeLoaded || !on ? '' : '<div class="wbs-mod-grp ndi-alarm"></div>'}
    <div class="wbs-mod-does">NDI OUT ${transmitter.n}</div>
  </section>`;
}

/**
 * Gives the slip count of a receiver as a red screen line ("<n> SLIP"), or nothing when it has not slipped.
 *
 * Why: a slip is a click in the audio (the buffer went empty or too full). The face shows it only when it happened,
 * so that a good receiver shows nothing more (NDI.WBSps.ca#2).
 */
function slipHtml(receiver: NdiReceiver): string {
  if (!(receiver.slips > 0)) return '';
  const tip = `${receiver.slips} slips since RECEIVE: the buffer (${receiver.buffer_ms} ms) went empty or too full, or the writer went back to the clock`;
  return `<span class="ndi-slips" title="${escapeMarkup(tip)}">${dotName(`${receiver.slips} SLIP`, COLUMNS, '', 'red')}</span>`;
}

/**
 * Gives the VIDEO group of a receiver: the video lamp, the VIDEO key and the gateway's screen. Nothing for a Tap from
 * before the video.
 *
 * Why: the video is taken by an outside gateway, and the face controls it.
 */
function videoHtml(receiver: NdiReceiver): string {
  const video = receiver.video;
  if (!video) return '';
  const gateway = ndi.rack.video_gateway ?? { url: '', error: '' };
  const state = !video.enable ? 'VID OFF' : video.present ? `${video.height} LN` : gateway.error ? 'NO GTWY' : !receiver.enable ? 'NO RECV' : 'NO VIDEO';
  const lampTitle = !video.enable ? 'no video' : video.present ? `video ${video.width}×${video.height} into the MXL flow ${video.flow}, delayed ${video.delay_milliseconds} ms` : video.error || 'no picture from the source';
  const tip = `${gateway.error || (gateway.url ? `video gateway ${gateway.url}` : 'no video gateway')}: click to type its address`;
  return `<div class="wbs-mod-grp">
      <div class="ndi-row"><i class="ndi-lamp ndi-video-lamp${video.present ? ' lit' : video.enable && video.error ? ' bad' : ''}" title="${escapeMarkup(lampTitle)}"></i>
        <button type="button" class="wbs-key${video.enable ? ' active' : ''}" data-ndi-video aria-pressed="${video.enable}" title="${escapeMarkup(video.enable ? 'Video on: press to stop the video' : 'Take the video of the source too, through the video gateway')}">VIDEO</button></div>
      <span class="ndi-screen" data-ndi-gateway role="button" tabindex="0" title="${escapeMarkup(tip)}">${dotName(state, COLUMNS, '', video.present ? 'green' : 'red')}</span>
    </div>`;
}

/**
 * Gives the HTML of one NDI IN module.
 *
 * Why: the face draws the rack again from the state at each change. Without a Tap, the module is idle (NO TAP).
 */
function receiverHtml(receiver: NdiReceiver): string {
  const on = ndi.online, runtimeLoaded = ndi.rack.runtime.loaded;
  const idle = on ? '' : ' ir-idle';
  const sourceName = !on ? 'NO TAP' : receiver.source || 'NO SOURCE';
  const lampTitle = !receiver.enable ? 'not receiving' : receiver.receiving ? `${receiver.channels} ch at ${receiver.rate / 1000} kHz from ${receiver.source}` : receiver.error || `nothing from ${receiver.source}`;
  return `<section class="wbs-mod ir-mod ndi-mod ndi-rx" data-ndi-rx="${receiver.n}" aria-label="NDI receiver ${receiver.n}">
    <div class="wbs-mod-top"><span>WBS</span><i class="wbs-screw"></i><span>M776</span></div>
    <div class="wbs-mod-grp${idle}" data-title="SOURCE">
      <span class="ndi-screen" data-ndi-source role="button" tabindex="0" title="${escapeMarkup(`${sourceName}: click to pick an NDI source`)}">${two(sourceName, receiver.receiving ? 'green' : 'red')}</span>
    </div>
    <div class="wbs-mod-grp${idle}">
      <div class="ndi-row"><i class="ndi-lamp${receiver.receiving ? ' lit' : receiver.enable && receiver.error ? ' bad' : ''}" title="${escapeMarkup(lampTitle)}"></i>
        <button type="button" class="wbs-key${receiver.enable ? ' active' : ''}" data-ndi-receive aria-pressed="${receiver.enable}"${runtimeLoaded ? '' : ' disabled'} title="${escapeMarkup(receiver.enable ? 'Receiving: press to let the source go' : 'Join the source (audio only)')}">RECEIVE</button></div>
      ${receiver.test === undefined ? '' : `<div class="ndi-row"><button type="button" class="wbs-key${receiver.test ? ' active lit' : ''}" data-ndi-test aria-pressed="${receiver.test}" title="TEST: the source sees PROGRAM from this receiver while the key is held. Its real tally is back when you let go">TEST</button></div>`}
    </div>
    ${on ? videoHtml(receiver) : ''}
    <div class="wbs-mod-grp ndi-meter${idle}">${bars(`rx${receiver.n}`, receiver.channels)}</div>
    <div class="wbs-mod-grp${idle}" data-title="OUT" title="${escapeMarkup(`${receiver.flow}: the MXL flow it writes, for the router and the receivers`)}">${dotName(receiver.label, COLUMNS, '', receiver.receiving ? 'green' : 'red')}${slipHtml(receiver)}</div>
    ${runtimeLoaded || !on ? '' : '<div class="wbs-mod-grp ndi-alarm"></div>'}
    <div class="wbs-mod-does">NDI IN ${receiver.n}</div>
  </section>`;
}

/**
 * The view of the NDI rack: it draws the modules, moves the meters and handles the clicks.
 *
 * Why: the XTM (Ward-Beck XTM console) shows this view under MOIP → NDI.
 */
export class NdiView {
  private meters = new Map<string, Pod22Rack8>();

  constructor(private element: HTMLElement) {}

  /**
   * Connects the view to the state, starts the polls while the view shows and draws the rack.
   *
   * Why: the XTM calls this once when it makes the view.
   */
  build(): this {
    ndi.onChange(() => this.render());
    ndi.onLevels(() => this.levels());
    ndi.watch(this.element);
    racks.watch(this.element); // The INPUT list needs the MXL flows.
    // a flow that goes or returns: the INPUT screen says GONE, or its name again
    racks.onChange(() => this.render());
    this.render();
    // the held TEST of a receiver's tally (XTM issue 449), before the click code: `tapOrHold` stops its clicks
    tapOrHold(this.element, (target) => {
      const number = +(target.closest<HTMLElement>('[data-ndi-rx]')?.dataset.ndiRx ?? 0);
      if (!number || !ndi.online || !target.closest('[data-ndi-test]')) return null;
      return heldTestKey({ name: `ndi/rx${number}/test`, route: '/api/ndi', body: (on, holder) => ({ test: { rx: number, on, holder } }), answered: () => { void ndi.poll(); } });
    });
    this.element.addEventListener('click', (clickEvent) => this.click(clickEvent));
    this.element.addEventListener('keydown', (keyEvent) => { if ((keyEvent.key === 'Enter' || keyEvent.key === ' ') && (keyEvent.target as HTMLElement).matches('[role="button"]')) this.click(keyEvent); });
    registerApiHover((hovered) => this.apiOf(hovered));
    return this;
  }

  /**
   * Draws all modules again and makes their meters. It does nothing while a dot menu or a dot keyboard is open.
   *
   * Why: a new drawing would close the menu or the keyboard while the user works in it.
   */
  private render(): void {
    if (document.querySelector('.dm-menu, .dm-kbd')) return;
    this.element.innerHTML = `<div class="wbs-bay ir-bay ndi-bay">${ndi.rack.tx.map(transmitterHtml).join('')}${ndi.rack.rx.map(receiverHtml).join('')}</div>`;
    this.meters = new Map([...this.element.querySelectorAll<HTMLElement>('[data-ndi-bars]')].map((barsElement) => [barsElement.dataset.ndiBars!, new Pod22Rack8(barsElement, 8, true)]));
    const runtime = ndi.rack.runtime;
    this.element.querySelectorAll('.ndi-alarm').forEach((alarm) => setDotAlarm(alarm, `NO NDI: ${runtime.error || 'the NDI runtime is not installed'}`, COLUMNS));
    this.levels();
  }

  /** Moves the meters to the levels of the last poll. Why: a module that does not send or receive shows no level. */
  private levels(): void {
    const level = (decibels: number[]) => (decibels.length ? { peak: decibels, rms: decibels } : null);
    for (const transmitter of ndi.rack.tx) this.meters.get(`tx${transmitter.n}`)?.render(transmitter.sending ? level(transmitter.dbfs) : null);
    for (const receiver of ndi.rack.rx) this.meters.get(`rx${receiver.n}`)?.render(receiver.receiving ? level(receiver.dbfs) : null);
  }

  /**
   * Handles a click (or Enter / Space) on a module: SEND, RECEIVE, VIDEO, NAME, INPUT, SOURCE or the gateway's screen.
   *
   * Why: one listener on the rack serves all modules, also after each new drawing.
   */
  private click(clickEvent: Event): void {
    const target = clickEvent.target as HTMLElement;
    const transmitterElement = target.closest<HTMLElement>('[data-ndi-tx]'), receiverElement = target.closest<HTMLElement>('[data-ndi-rx]');
    if (!ndi.online || (!transmitterElement && !receiverElement)) return;
    if (transmitterElement) {
      const number = +transmitterElement.dataset.ndiTx!, transmitter = ndi.rack.tx[number - 1]!;
      if (target.closest('[data-ndi-send]')) { ndi.set({ tx: { n: number, enable: !transmitter.enable } }); return; }
      if (target.closest('[data-ndi-name]')) { openDotKeyboard({ title: `NDI OUT ${number} NAME`, value: transmitter.name, maximum: 32, done: (name) => ndi.set({ tx: { n: number, name } }) }); return; }
      const inputScreen = target.closest<HTMLElement>('[data-ndi-src]');
      if (inputScreen) {
        clickEvent.preventDefault();
        if (dotMenuOpenFrom(inputScreen)) { closeDotMenu(); return; }
        // The list has no receiver flows: an NDI source sent out again as NDI makes a loop.
        const choices: DotChoice[] = [{ value: '', label: 'NO INPUT' }, ...racks.flows
          .filter((flow) => !flow.id.startsWith('wbs-ndi-rx'))
          .map((flow) => ({ value: flow.id, label: `${flow.label || flow.id}${flow.channels ? ` (${flow.channels})` : ''}`, title: `${flow.id} · ${flow.rate / 1000} kHz` }))];
        openDotMenu(inputScreen, heldPick('ndi-out', choices, transmitter.src, transmitter.src_label), transmitter.src, (flowId) => ndi.set({ tx: { n: number, src: flowId, enable: flowId ? true : transmitter.enable } }), undefined, `NDI OUT ${number} input`);
      }
      return;
    }
    const number = +receiverElement!.dataset.ndiRx!, receiver = ndi.rack.rx[number - 1]!;
    if (target.closest('[data-ndi-receive]')) { ndi.set({ rx: { n: number, enable: !receiver.enable } }); return; }
    if (target.closest('[data-ndi-video]')) { ndi.set({ rx: { n: number, video: !receiver.video?.enable } }); return; }
    if (target.closest('[data-ndi-gateway]')) {
      openDotKeyboard({ title: 'VIDEO GATEWAY ADDRESS', value: ndi.rack.video_gateway?.url ?? '', maximum: 64, anyCase: true, done: (address) => ndi.set({ video_gateway: address }) });
      return;
    }
    const sourceScreen = target.closest<HTMLElement>('[data-ndi-source]');
    if (sourceScreen) {
      clickEvent.preventDefault();
      if (dotMenuOpenFrom(sourceScreen)) { closeDotMenu(); return; }
      const choices: DotChoice[] = [{ value: '', label: 'NO SOURCE' }, ...ndi.rack.sources.map((source) => ({ value: source.name, label: source.name, title: source.url }))];
      if (receiver.source && !ndi.rack.sources.some((source) => source.name === receiver.source)) choices.push({ value: receiver.source, label: `${receiver.source} (NOT HEARD)` });
      openDotMenu(sourceScreen, choices, receiver.source, (sourceName) => ndi.set({ rx: { n: number, source: sourceName, enable: !!sourceName } }), undefined, `NDI IN ${number} source`);
    }
  }

  /**
   * Gives the API (Application Programming Interface) call of the control under the pointer (null: not a control of this rack).
   *
   * Why: the API hover shows the user the GET and POST of each control.
   */
  private apiOf(hovered: Element): ApiTarget | null {
    if (!this.element.contains(hovered)) return null;
    const control = hovered as HTMLElement;
    const transmitterElement = control.closest<HTMLElement>('[data-ndi-tx]'), receiverElement = control.closest<HTMLElement>('[data-ndi-rx]');
    if (transmitterElement) {
      const number = +transmitterElement.dataset.ndiTx!, transmitter = ndi.rack.tx[number - 1]!, index = number - 1;
      const module = `NDI OUT ${number}`, does = 'An MXL flow out as an NDI audio source';
      if (control.dataset?.ndiSend !== undefined) return { module, does, control: 'SEND', value: String(transmitter.enable), range: 'true | false', method: 'POST', path: '/api/ndi', body: { tx: { n: number, enable: !transmitter.enable } }, read: `/api/ndi → .tx[${index}].enable` };
      if (control.dataset?.ndiSrc !== undefined) return { module, does, control: 'INPUT', value: transmitter.src || 'nothing', range: 'an MXL flow id; "" nothing', method: 'POST', path: '/api/ndi', body: { tx: { n: number, src: transmitter.src || '<flow id>' } }, read: `/api/ndi → .tx[${index}].src` };
      if (control.dataset?.ndiName !== undefined) return { module, does, control: 'NAME', value: transmitter.name, range: 'up to 32 characters', method: 'POST', path: '/api/ndi', body: { tx: { n: number, name: transmitter.name } }, read: `/api/ndi → .tx[${index}].name` };
    }
    if (receiverElement) {
      const number = +receiverElement.dataset.ndiRx!, receiver = ndi.rack.rx[number - 1]!, index = number - 1;
      const module = `NDI IN ${number}`, does = `An NDI source into the MXL pool as ${receiver.flow}`;
      if (control.dataset?.ndiReceive !== undefined) return { module, does, control: 'RECEIVE', value: String(receiver.enable), range: 'true | false', method: 'POST', path: '/api/ndi', body: { rx: { n: number, enable: !receiver.enable } }, read: `/api/ndi → .rx[${index}].enable` };
      if (control.dataset?.ndiVideo !== undefined) return { module, does, control: 'VIDEO', value: String(receiver.video?.enable), range: 'true | false', method: 'POST', path: '/api/ndi', body: { rx: { n: number, video: !receiver.video?.enable } }, read: `/api/ndi → .rx[${index}].video` };
      if (control.dataset?.ndiGateway !== undefined) return { module, does, control: 'VIDEO GATEWAY', value: ndi.rack.video_gateway?.url || 'none', range: 'an http:// address; "" none (all receivers)', method: 'POST', path: '/api/ndi', body: { video_gateway: ndi.rack.video_gateway?.url ?? '' }, read: '/api/ndi → .video_gateway' };
      if (control.dataset?.ndiSource !== undefined) return { module, does, control: 'SOURCE', value: receiver.source || 'nothing', range: 'an NDI source name (.sources)', method: 'POST', path: '/api/ndi', body: { rx: { n: number, source: receiver.source || '<NDI source>' } }, read: `/api/ndi → .rx[${index}].source` };
    }
    return null;
  }
}
