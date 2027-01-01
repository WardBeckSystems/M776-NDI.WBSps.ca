/*! Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca). */
/**
 * The state of the NDI (Network Device Interface) rack in the XTM (Ward-Beck XTM console): a copy of GET /api/ndi, and
 * the POSTs that change it.
 *
 * Why a separate file: the face (index.ts) draws the rack, and this file talks to the Tap. The Tap runs NDI®
 * (this repository's rust/): four transmitters and four receivers of NDI audio, in and out of the MXL (Media eXchange
 * Layer) pool.
 * NDI® is a registered trademark of Vizrt NDI AB.
 */

import { ShownTimer } from '../../src/modules/visible-loop';
import { tapBase } from '../../src/core/tap-base';

/** The Tap's address. Why: the Tap serves /api/ndi on this machine. */
const DAEMON = tapBase();

/** One transmitter, as GET /api/ndi gives it in `.tx`. Why: the face draws an NDI OUT module from it. */
export interface NdiTransmitter {
  n: number; enable: boolean; name: string; src: string; src_label: string; channels: number; rate: number;
  connections: number; dbfs: number[]; sending: boolean; error: string;
}
/** One receiver, as GET /api/ndi gives it in `.rx`. Why: the face draws an NDI IN module from it. */
export interface NdiReceiver {
  n: number; enable: boolean; source: string; flow: string; label: string; channels: number; rate: number;
  connections: number; age_s: number; receiving: boolean; dbfs: number[]; error: string;
  /** The slips since RECEIVE: the buffer went empty or too full, or the writer went back to "now" (NDI#2). */
  slips: number;
  /** The video of SOURCE, taken by the outside gateway (WardBeckSystems/XTM.WBSps.ca#278). A Tap from before it gives none. */
  video?: NdiVideo;
  /** The audio in the receiver's buffer, in milliseconds (20 … 140; it changes all the time). */
  buffer_ms: number;
  /** The receiver is under a held TEST and sends PROGRAM to its source (WardBeckSystems/XTM.WBSps.ca#449). A Tap from before it gives none. */
  test?: boolean;
}
/** One receiver's video, as GET /api/ndi gives it in `.rx[n].video`. Why: the face draws the VIDEO key, lamp and screen. */
export interface NdiVideo { enable: boolean; present: boolean; flow: string; width: number; height: number; delay_milliseconds: number; error: string }
/** One NDI source that the finder hears. Why: the SOURCE list shows these. */
export interface NdiSource { name: string; url: string }
/** The whole reply of GET /api/ndi. Why: the face reads all its values from this one object. */
export interface Ndi {
  runtime: { loaded: boolean; version: string; path: string; error: string };
  sources: NdiSource[]; tx: NdiTransmitter[]; rx: NdiReceiver[]; refused: string | null;
  /** The outside video gateway: its address ("": none) and why it does not answer ("": it does). */
  video_gateway?: { url: string; error: string };
}

/** The number of transmitters, and of receivers. Why: it must agree with SLOTS in rust/src/lib.rs. */
const SLOTS = 4;
/**
 * Gives an empty rack: all off, default names, no levels.
 *
 * Why: the face draws this rack before the first reply, and when the Tap does not answer.
 */
export const fresh = (): Ndi => ({
  runtime: { loaded: false, version: '', path: '', error: '' },
  sources: [],
  tx: Array.from({ length: SLOTS }, (_, index) => ({ n: index + 1, enable: false, name: `WBS NDI ${index + 1}`, src: '', src_label: '', channels: 0, rate: 0, connections: 0, dbfs: [], sending: false, error: '' })),
  rx: Array.from({ length: SLOTS }, (_, index) => ({ n: index + 1, enable: false, source: '', flow: `wbs-ndi-rx${index + 1}`, label: `NDI RX ${index + 1}`, channels: 0, rate: 0, connections: 0, age_s: -1, receiving: false, dbfs: [], error: '', slips: 0, buffer_ms: 0 })),
  refused: null,
});

/**
 * Polls GET /api/ndi each 100 milliseconds while the NDI rack shows, and sends changes with POST /api/ndi.
 *
 * Why: the face must show the state and the levels of the transmitters and receivers. The poll stops when the rack
 * is hidden, so that hidden views do not load the Tap ("lazy off screen").
 */
class NdiState {
  rack: Ndi = fresh();
  online = false;
  private listeners = new Set<() => void>();
  private meters = new Set<() => void>();
  private shape = '';
  private timer = new ShownTimer(100, () => void this.poll());
  private busy = false;

  /** Adds a listener for a change other than the levels. Why: the face draws the rack again only then. */
  onChange(listener: () => void): () => void { this.listeners.add(listener); return () => this.listeners.delete(listener); }
  /** Adds a listener that runs after each poll. Why: the meters move with each poll. */
  onLevels(listener: () => void): () => void { this.meters.add(listener); return () => this.meters.delete(listener); }
  /** Calls each change listener. Why: one place tells the face to draw the rack again. */
  private emit(): void { this.listeners.forEach((listener) => listener()); }
  /** Polls only while `element` shows on the screen. Why: hidden views must not load the Tap. */
  watch(element: Element): void { this.timer.watch(element); }

  /**
   * Gets GET /api/ndi once. When the Tap does not answer, the rack goes empty and offline.
   *
   * Why: the timer calls this each 100 milliseconds. `busy` stops a second poll while one is open.
   */
  async poll(): Promise<void> {
    if (this.busy) return;
    this.busy = true;
    try {
      this.rack = await (await fetch(`${DAEMON}/api/ndi`, { cache: 'no-store' })).json();
      this.online = true;
    } catch {
      if (this.online) { this.online = false; this.rack = fresh(); this.shape = ''; this.emit(); }
      return;
    } finally { this.busy = false; }
    // The shape is the reply without the levels and the buffer fill. The face draws the rack again only when the
    // shape changes.
    const shape = JSON.stringify(this.rack, (key, value) => (key === 'dbfs' || key === 'age_s' || key === 'buffer_ms' ? undefined : value));
    if (shape !== this.shape) { this.shape = shape; this.emit(); }
    this.meters.forEach((listener) => listener());
  }

  /**
   * Sends a change to a transmitter or a receiver with POST /api/ndi. The face shows the change at once.
   *
   * Why: the user sees the key change without a wait. The reply, then a poll, give the Tap's true state.
   */
  set(change: { tx?: Partial<NdiTransmitter> & { n: number }; rx?: Partial<Omit<NdiReceiver, 'video'>> & { n: number; video?: boolean }; video_gateway?: string }): void {
    if (!this.online) return;
    if (change.tx) Object.assign(this.rack.tx[change.tx.n - 1]!, change.tx);
    if (change.rx) {
      const { video, ...settings } = change.rx;
      const receiver = this.rack.rx[settings.n - 1]!;
      Object.assign(receiver, settings);
      if (video !== undefined && receiver.video) receiver.video.enable = video;
    }
    this.shape = '';
    this.emit();
    void fetch(`${DAEMON}/api/ndi`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(change) })
      .then(async (response) => { if (response.ok) { const reply = await response.json(); if (reply && reply.tx) this.rack = reply; } })
      .catch(() => {})
      .finally(() => { this.shape = ''; void this.poll(); });
  }
}

/** The one NDI state of the XTM. Why: all faces of the rack share one poll. */
export const ndi = new NdiState();
