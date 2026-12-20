// SPDX-License-Identifier: GPL-3.0-or-later
import * as Dialog from "@radix-ui/react-dialog";
import { type ComponentProps, type KeyboardEvent, type ReactNode, useState } from "react";

/**
 * Where focus goes when a dialog closes: back to what had it when the dialog opened (a button, the
 * file list after Delete), or, if that is gone, the screen's title, so it is never lost to the page.
 */
function returnFocus(opener: Element | null) {
  const target = opener instanceof HTMLElement && opener.isConnected ? opener : document.querySelector<HTMLElement>("main h1, h1");
  target?.focus();
}

const TABBABLE = 'button, [href], input, select, textarea, [tabindex]:not([tabindex="-1"])';

/**
 * Option+Tab, which is Tab for every control in WebKit on macOS when the system's keyboard
 * navigation is off: Radix's trap only loops a plain Tab, so this one would leave the dialog for
 * an invisible focus guard. Loop it the same way (K-8.5).
 */
function loopOptionTab(e: KeyboardEvent<HTMLDivElement>) {
  if (e.key !== "Tab" || !e.altKey || e.ctrlKey || e.metaKey) return;
  const stops = [...e.currentTarget.querySelectorAll<HTMLElement>(TABBABLE)].filter(
    (el) => !el.matches(":disabled") && (el.checkVisibility?.() ?? true),
  );
  if (stops.length === 0) return;
  e.preventDefault();
  const at = stops.indexOf(document.activeElement as HTMLElement);
  const next = e.shiftKey ? (at <= 0 ? stops.length - 1 : at - 1) : (at + 1) % stops.length;
  stops[next]?.focus();
}

/** The dialog shell shared by the cheat sheet and the confirmations: overlay, centred card, focus
 * trap, Escape to close, and focus back where it was (K-8.5). */
export function Modal({
  open,
  onOpenChange,
  width,
  className = "",
  children,
  onCloseAutoFocus,
  onKeyDown,
  ...content
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** Card width in px, capped to the window. */
  width: number;
  children: ReactNode;
} & Omit<ComponentProps<typeof Dialog.Content>, "children">) {
  // Radix gives focus back to a Dialog.Trigger, and these dialogs open from code (a key, a button
  // elsewhere): remember the element that had focus before the dialog took it. Read while
  // rendering the change to open, before the commit (and any autoFocus inside) moves focus.
  const [opener, setOpener] = useState<Element | null>(() => (open ? document.activeElement : null));
  const [wasOpen, setWasOpen] = useState(open);
  if (open !== wasOpen) {
    setWasOpen(open);
    if (open) setOpener(document.activeElement);
  }
  return (
    <Dialog.Root open={open} onOpenChange={onOpenChange}>
      <Dialog.Portal>
        <Dialog.Overlay className="fixed inset-0 bg-bg/70 backdrop-blur-sm" />
        <Dialog.Content
          style={{ width: `min(${width}px, calc(100vw - 32px))` }}
          className={`fixed top-1/2 left-1/2 max-h-[85vh] -translate-x-1/2 -translate-y-1/2 overflow-auto rounded-xl border border-border bg-surface p-[22px] text-text shadow-3 ${className}`}
          {...content}
          onKeyDown={(e) => {
            onKeyDown?.(e);
            if (!e.defaultPrevented) loopOptionTab(e);
          }}
          onCloseAutoFocus={(e) => {
            onCloseAutoFocus?.(e);
            if (e.defaultPrevented) return;
            e.preventDefault();
            returnFocus(opener);
          }}
        >
          {children}
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
