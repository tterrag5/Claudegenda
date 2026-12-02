import { useEffect, useState } from 'react';
import { Download, X } from 'lucide-react';
import { api, listenEvent } from '../api';

interface UpdateInfo {
  version: string;
  notes?: string | null;
}

/** A thin bar shown only when a newer release is out. Installing restarts Agenda. */
export function UpdateBar() {
  const [update, setUpdate] = useState<UpdateInfo | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');

  useEffect(() => {
    let unlisten = () => {};
    listenEvent<UpdateInfo>('update-available', (info) => setUpdate(info)).then((u) => {
      unlisten = u;
    });
    return () => unlisten();
  }, []);

  if (!update) return null;

  const install = async () => {
    setBusy(true);
    setError('');
    try {
      await api.updateInstall();
    } catch (e: any) {
      setError(String(e?.message || e));
      setBusy(false);
    }
  };

  return (
    <div className="update-bar">
      <span>
        Agenda {update.version} is available.
        {error && <span className="update-error"> {error}</span>}
      </span>
      <div style={{ display: 'flex', gap: 6 }}>
        <button type="button" className="btn btn-primary" style={{ width: 150, justifyContent: 'center' }} disabled={busy} onClick={install}>
          <Download size={13} /> {busy ? 'Updating…' : 'Update and restart'}
        </button>
        <button type="button" className="btn btn-icon btn-ghost" title="Later" disabled={busy} onClick={() => setUpdate(null)}>
          <X size={14} />
        </button>
      </div>
    </div>
  );
}
