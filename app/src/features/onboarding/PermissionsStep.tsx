// SPDX-License-Identifier: GPL-3.0-or-later
// Onboarding step 2: what the OS may ask, per OS (ARCHITECTURE §8, Permissions port). Calm and
// plain, no mascot (DESIGN.md §2). The webview only names a settings page; Rust opens it.
import { ExternalLink } from "lucide-react";
import { type ReactNode, useEffect, useState } from "react";
import { FormattedMessage } from "react-intl";

import { commands, type PermissionsView, type SettingsPane } from "../../bindings";
import { currentOs, type Os } from "../../shell/platform";
import { activeScans, useScans } from "../browse/useScans";
import { PRIMARY, SECONDARY, type StepProps, StepFrame } from "./StepFrame";

/** The permission status, read again whenever the window gets focus back (the user may have
 * just changed it in the OS settings). */
function usePermissions(): PermissionsView | undefined {
  const [status, setStatus] = useState<PermissionsView>();
  useEffect(() => {
    let live = true;
    const read = () =>
      void commands
        .permissionsStatus()
        .then((r) => live && r.status === "ok" && setStatus(r.data))
        .catch(() => {});
    read();
    window.addEventListener("focus", read);
    return () => {
      live = false;
      window.removeEventListener("focus", read);
    };
  }, []);
  return status;
}

function OpenSettings({ pane, label }: { pane: SettingsPane; label: string }) {
  return (
    <button type="button" className={SECONDARY} onClick={() => void commands.permissionsOpenSettings(pane).catch(() => {})}>
      <ExternalLink size={16} strokeWidth={1.9} aria-hidden="true" />
      <FormattedMessage id={label} />
    </button>
  );
}

function Part({ title, children }: { title: string; children: ReactNode }) {
  return (
    <div className="grid justify-items-start gap-2 rounded-lg border border-border bg-surface p-4 shadow-1">
      <h2 className="font-semibold">
        <FormattedMessage id={title} />
      </h2>
      {children}
    </div>
  );
}

function Warning({ id }: { id: string }) {
  return (
    <p role="note" className="rounded-md bg-amber-soft px-3 py-2 text-text">
      <FormattedMessage id={id} />
    </p>
  );
}

function MacGuide({ status, unreadable }: { status?: PermissionsView; unreadable: boolean }) {
  const fda = status?.full_disk_access;
  return (
    <>
      <Part title="onboarding.permissions.mac.foldersTitle">
        <p className="text-muted">
          <FormattedMessage id="onboarding.permissions.mac.foldersBody" />
        </p>
        {unreadable && <Warning id="onboarding.permissions.mac.unreadable" />}
        <OpenSettings pane="files_and_folders" label="onboarding.permissions.mac.openFolders" />
      </Part>
      <Part title="onboarding.permissions.mac.fdaTitle">
        <p className="text-muted">
          <FormattedMessage id="onboarding.permissions.mac.fdaBody" />
        </p>
        {fda !== undefined && fda !== null && (
          <span className={`rounded-full px-2 text-xs ${fda ? "bg-sage-soft text-text" : "bg-surface-2 text-muted"}`}>
            <FormattedMessage id={fda ? "onboarding.permissions.allowed" : "onboarding.permissions.notAllowed"} />
          </span>
        )}
        <OpenSettings pane="full_disk_access" label="onboarding.permissions.mac.openFda" />
      </Part>
    </>
  );
}

function WindowsGuide({ status }: { status?: PermissionsView }) {
  const cfa = status?.controlled_folder_access;
  if (cfa === false) {
    return (
      <p className="text-muted">
        <FormattedMessage id="onboarding.permissions.windows.nothing" />
      </p>
    );
  }
  return (
    <Part title="onboarding.permissions.windows.cfaTitle">
      {cfa ? (
        <Warning id="onboarding.permissions.windows.cfaOn" />
      ) : (
        <p className="text-muted">
          <FormattedMessage id="onboarding.permissions.windows.cfaMaybe" />
        </p>
      )}
      <p className="text-muted">
        <FormattedMessage id="onboarding.permissions.windows.cfaHow" />
      </p>
      <OpenSettings pane="controlled_folder_access" label="onboarding.permissions.windows.open" />
    </Part>
  );
}

/** The guide for `os`, without the step around it. `unreadable`: a scan couldn't read a folder. */
export function PermissionsGuide({ os, unreadable = false }: { os: Os; unreadable?: boolean }) {
  const status = usePermissions();
  return (
    <div className="grid gap-3">
      {os === "macos" ? (
        <MacGuide status={status} unreadable={unreadable} />
      ) : os === "windows" ? (
        <WindowsGuide status={status} />
      ) : (
        <p className="text-muted">
          <FormattedMessage id="onboarding.permissions.linux" />
        </p>
      )}
    </div>
  );
}

export function PermissionsStep({ next, os = currentOs() }: StepProps & { os?: Os }) {
  const scans = useScans();
  // A folder macOS kept from Kipple fails its scan as unreadable, or has unreadable subfolders.
  const unreadable = scans.some((s) => s.failure === "scan_unreadable" || (s.unreadable ?? 0) > 0);
  const confirm = () => {
    // Those may be readable now: scan again (once the scans have finished; a running one picks
    // the new access up as it goes).
    if (unreadable && activeScans(scans).length === 0) void commands.scanStart(null).catch(() => {});
    next();
  };
  return (
    <StepFrame
      step="permissions"
      title={<FormattedMessage id="onboarding.permissions.title" />}
      actions={
        <button type="button" className={PRIMARY} onClick={confirm}>
          <FormattedMessage id="onboarding.continue" />
        </button>
      }
    >
      <PermissionsGuide os={os} unreadable={unreadable} />
    </StepFrame>
  );
}
