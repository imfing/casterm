const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

export const faviconEl = $<HTMLLinkElement>('favicon');
export const progressEl = $<HTMLDivElement>('progress');
export const toastEl = $<HTMLDivElement>('toast');
export const termEl = $<HTMLDivElement>('term');
export const measureEl = $<HTMLSpanElement>('measure');
export const cursorEl = $<HTMLDivElement>('cursor');
export const inputEl = $<HTMLTextAreaElement>('input');
export const statusEl = $<HTMLDivElement>('status');
export const settingsEl = $<HTMLFormElement>('settings');

export const isMac = navigator.platform.startsWith('Mac');
export const utf8 = new TextEncoder();
export const utf8dec = new TextDecoder();
