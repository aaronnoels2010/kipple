// SPDX-License-Identifier: GPL-3.0-or-later
import * as Dialog from "@radix-ui/react-dialog";
import type { ComponentProps, ReactNode } from "react";

/** The dialog shell shared by the cheat sheet and the confirmations: overlay, centred card, focus trap. */
export function Modal({
  open,
  onOpenChange,
  width,
  className = "",
  children,
  ...content
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** Card width in px, capped to the window. */
  width: number;
  children: ReactNode;
} & Omit<ComponentProps<typeof Dialog.Content>, "children">) {
  return (
    <Dialog.Root open={open} onOpenChange={onOpenChange}>
      <Dialog.Portal>
        <Dialog.Overlay className="fixed inset-0 bg-bg/70 backdrop-blur-sm" />
        <Dialog.Content
          style={{ width: `min(${width}px, calc(100vw - 32px))` }}
          className={`fixed top-1/2 left-1/2 max-h-[85vh] -translate-x-1/2 -translate-y-1/2 overflow-auto rounded-xl border border-border bg-surface p-[22px] text-text shadow-3 ${className}`}
          {...content}
        >
          {children}
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
