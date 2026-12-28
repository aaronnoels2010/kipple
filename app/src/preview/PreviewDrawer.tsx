// SPDX-License-Identifier: GPL-3.0-or-later
import * as Dialog from "@radix-ui/react-dialog";
import { X } from "lucide-react";
import type { ReactNode, RefObject } from "react";
import { useIntl } from "react-intl";

import { IconButton } from "../components/IconButton";

/**
 * A preview over the screen, from the side (DESIGN.md §7). It is a modal dialog, so the focus
 * moves into it and returns when Escape, Space (outside a control) or its close button closes it.
 */
export function PreviewDrawer({
  open,
  title,
  wide = false,
  onClose,
  returnFocus,
  children,
}: {
  open: boolean;
  title: ReactNode;
  wide?: boolean;
  onClose: () => void;
  /** Where the focus goes back to: Radix only returns it to a `Dialog.Trigger`, and there is none. */
  returnFocus: RefObject<HTMLElement | null>;
  children: ReactNode;
}) {
  const intl = useIntl();
  return (
    <Dialog.Root open={open} onOpenChange={(next) => !next && onClose()}>
      <Dialog.Portal>
        <Dialog.Overlay className="fixed inset-0 bg-bg/60" />
        <Dialog.Content
          aria-modal="true"
          aria-describedby={undefined}
          data-preview-drawer=""
          onCloseAutoFocus={(e) => {
            e.preventDefault();
            returnFocus.current?.focus();
          }}
          onKeyDown={(e) => {
            if (e.key === " " && e.target === e.currentTarget) {
              e.preventDefault();
              onClose();
            }
          }}
          className={`fixed inset-y-0 end-0 flex flex-col gap-3 overflow-auto border-s border-border bg-bg p-4 text-text shadow-3 ${
            wide ? "w-[min(560px,calc(100vw-32px))]" : "w-[min(340px,calc(100vw-32px))]"
          }`}
        >
          <div className="flex items-center justify-between gap-3">
            <Dialog.Title className="min-w-0 truncate font-display text-lg font-semibold font-soft">{title}</Dialog.Title>
            <Dialog.Close asChild>
              <IconButton icon={X} label={intl.formatMessage({ id: "quicklook.close" })} />
            </Dialog.Close>
          </div>
          {children}
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
