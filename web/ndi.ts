/*! Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca). */
/**
 * NDI®, run by the Ward-Beck Audio Tap (this repo's rust/, /api/ndi): four transmitters and four receivers of NDI
 * audio, in and out of the MXL pool. Polled ten times a second while the rack shows (its meters).
 */

import { ShownTimer } from '../../src/modules/visible-loop';

const DAEMON = 'http://localhost:8467';

export interface NdiTx {
  n: number; enable: boolean; name: string; src: string; src_label: string; channels: number; rate: number;
  connections: number; dbfs: number[]; sending: boolean; error: string;
}
export interface NdiRx {
  n: number; enable: boolean; source: string; flow: string; label: string; channels: number; rate: number;
  connections: number; age_s: number; receiving: boolean; dbfs: number[]; error: string;
}
export interface NdiSource { name: string; url: string }
export interface Ndi {
  runtime: { loaded: boolean; version: string; path: string; error: string };
  sources: NdiSource[]; tx: NdiTx[]; rx: NdiRx[]; refused: string | null;
}

const SLOTS = 4;
export const fresh = (): Ndi => ({
  runtime: { loaded: false, version: '', path: '', error: '' },
  sources: [],
  tx: Array.from({ length: SLOTS }, (_, k) => ({ n: k + 1, enable: false, name: `WBS NDI ${k + 1}`, src: '', src_label: '', channels: 0, rate: 0, connections: 0, dbfs: [], sending: false, error: '' })),
  rx: Array.from({ length: SLOTS }, (_, k) => ({ n: k + 1, enable: false, source: '', flow: `wbs-ndi-rx${k + 1}`, label: `NDI RX ${k + 1}`, channels: 0, rate: 0, connections: 0, age_s: -1, receiving: false, dbfs: [], error: '' })),
  refused: null,
});

class NdiState {
  a: Ndi = fresh();
  online = false;
  private listeners = new Set<() => void>();
  private meters = new Set<() => void>();
  private shape = '';
  private timer = new ShownTimer(100, () => void this.poll());
  private busy = false;

  /** something other than the levels changed: the rack is drawn again */
  onChange(cb: () => void): () => void { this.listeners.add(cb); return () => this.listeners.delete(cb); }
  /** every poll: the meters */
  onLevels(cb: () => void): () => void { this.meters.add(cb); return () => this.meters.delete(cb); }
  private emit(): void { this.listeners.forEach((cb) => cb()); }
  watch(el: Element): void { this.timer.watch(el); }

  async poll(): Promise<void> {
    if (this.busy) return;
    this.busy = true;
    try {
      this.a = await (await fetch(`${DAEMON}/api/ndi`, { cache: 'no-store' })).json();
      this.online = true;
    } catch {
      if (this.online) { this.online = false; this.a = fresh(); this.shape = ''; this.emit(); }
      return;
    } finally { this.busy = false; }
    // the shape without the levels: the rack is drawn again only when that changes
    const shape = JSON.stringify(this.a, (k, v) => (k === 'dbfs' || k === 'age_s' ? undefined : v));
    if (shape !== this.shape) { this.shape = shape; this.emit(); }
    this.meters.forEach((cb) => cb());
  }

  /** Send a change to a transmitter or a receiver; shown at once. */
  set(change: { tx?: Partial<NdiTx> & { n: number }; rx?: Partial<NdiRx> & { n: number } }): void {
    if (!this.online) return;
    if (change.tx) Object.assign(this.a.tx[change.tx.n - 1]!, change.tx);
    if (change.rx) Object.assign(this.a.rx[change.rx.n - 1]!, change.rx);
    this.shape = '';
    this.emit();
    void fetch(`${DAEMON}/api/ndi`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(change) })
      .then(async (r) => { if (r.ok) { const v = await r.json(); if (v && v.tx) this.a = v; } })
      .catch(() => {})
      .finally(() => { this.shape = ''; void this.poll(); });
  }
}

export const ndi = new NdiState();
