import { useEffect, useState } from 'react';
import { useTranslation } from '../../i18n/useTranslation';
import { bridge, type CompatibleProfile } from '../../services/bridge';

const field = 'block w-full min-w-0 rounded-lg border border-[var(--ac-border)] bg-[var(--ac-bg-canvas)] p-2 text-xs text-[var(--ac-text)]';
const button = 'rounded-lg px-3 py-2 text-xs font-semibold bg-[var(--ac-control)] hover:bg-[var(--ac-control-hover)] disabled:opacity-50';

export function CompatibleProfiles({ connected, chatBusy }: { connected: boolean; chatBusy: boolean }) {
  const ar = useTranslation().lang === 'ar';
  const [profiles, setProfiles] = useState<CompatibleProfile[]>([]);
  const [open, setOpen] = useState(false);
  const [name, setName] = useState('');
  const [base, setBase] = useState('');
  const [key, setKey] = useState('');
  const [model, setModel] = useState('');
  const [catalog, setCatalog] = useState<string[]>([]);
  const [chosen, setChosen] = useState<Record<string, string>>({});
  const [pending, setPending] = useState('');
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');

  useEffect(() => {
    if (!connected) return;
    let current = true;
    bridge.compatibleProfiles().then(
      data => { if (current) setProfiles(data); },
      err => { if (current) setError(err.message); },
    );
    return () => { current = false; };
  }, [connected]);

  function resetModels() {
    setModel('');
    setCatalog([]);
    setError('');
  }

  function resetForm() {
    resetModels();
    setName('');
    setBase('');
    setKey('');
    setOpen(false);
  }

  async function run(operation: string, task: () => Promise<void>) {
    setPending(operation);
    setError('');
    setNotice('');
    try { await task(); }
    catch (e) { setError(e instanceof Error ? e.message : String(e)); }
    finally { setPending(''); }
  }

  const disabled = !connected || Boolean(pending);
  const ready = Boolean(name.trim() && base.trim());
  return (
    <section className="space-y-3 rounded-xl border border-[var(--ac-border)] bg-[var(--ac-bg-surface)] p-4 text-xs text-[var(--ac-text)]">
      <div className="flex items-center justify-between gap-2">
        <h4 className="font-bold">{ar ? 'مزودات متوافقة مع OpenAI' : 'OpenAI-compatible providers'}</h4>
        <button type="button" className={button} disabled={!!pending} aria-expanded={open}
          onClick={() => { setNotice(''); if (open) resetForm(); else setOpen(true); }}>
          {open ? (ar ? 'إلغاء' : 'Cancel') : (ar ? 'إضافة مزود' : 'Add provider')}
        </button>
      </div>
      {profiles.map(p => {
        const id = p.ids.includes(chosen[p.name]) ? chosen[p.name] : p.ids[0];
        return (
          <div key={p.name} className="flex flex-wrap items-center gap-2 border-t border-[var(--ac-border)] pt-3">
            <div className="min-w-0 flex-1">
              <strong dir="ltr">{p.name}</strong>
              <div dir="ltr" className="truncate text-[var(--ac-text-muted)]" title={p.origin}>{p.origin}</div>
            </div>
            <select aria-label={`${p.name} ${ar ? 'النموذج' : 'model'}`} dir="ltr" value={id || ''}
              className={`${field} sm:w-1/2`} disabled={disabled || !id}
              onChange={e => setChosen({ ...chosen, [p.name]: e.target.value })}>
              {p.ids.map(item => <option key={item}>{item}</option>)}
            </select>
            <button type="button" className={button} disabled={disabled || chatBusy || !id}
              onClick={() => run('switch', async () => {
                await bridge.switchModel(`${p.name}:${id}`);
                setNotice(`${ar ? 'تم اختيار' : 'Selected'} ${p.name} · ${id}`);
              })}>{ar ? 'استخدام' : 'Use'}</button>
          </div>
        );
      })}
      {open && (
        <form className="space-y-3" onSubmit={e => {
          e.preventDefault();
          if (!ready || !model.trim() || disabled) return;
          void run('save', async () => {
            setProfiles(await bridge.addCompatibleProfile(name.trim(), base.trim(), key.trim(), model.trim(), catalog));
            setNotice(`${ar ? 'تم حفظ' : 'Saved'} ${name.trim()}`);
            resetForm();
          });
        }}>
          <fieldset disabled={disabled} className="grid min-w-0 gap-3">
            <label>{ar ? 'اسم المزود' : 'Provider name'}
              <input required className={field} dir="ltr" maxLength={64} value={name} placeholder="team-gateway"
                onChange={e => setName(e.target.value)} />
            </label>
            <label>{ar ? 'عنوان الخدمة' : 'Base URL'}
              <input required type="url" dir="ltr" className={field} value={base} placeholder="https://api.example.com/v1"
                onChange={e => { setBase(e.target.value); resetModels(); }} />
            </label>
            <label>{ar ? 'مفتاح API (اختياري للخادم المحلي)' : 'API key (optional for localhost)'}
              <input type="password" dir="ltr" autoComplete="off" className={field} value={key}
                onChange={e => { setKey(e.target.value); setError(''); }} />
            </label>
            <div className="flex flex-wrap items-end gap-2">
              <label className="min-w-0 flex-1">{ar ? 'النموذج الافتراضي' : 'Default model'}
                {catalog.length ? (
                  <select className={field} dir="ltr" value={model} onChange={e => setModel(e.target.value)}>
                    {catalog.map(id => <option key={id}>{id}</option>)}
                  </select>
                ) : (
                  <input dir="ltr" className={field} value={model} onChange={e => setModel(e.target.value)}
                    placeholder={ar ? 'أدخل معرف النموذج أو اجلب القائمة' : 'Enter an ID or fetch models'} />
                )}
              </label>
              <button className={button} type="button" disabled={!ready} onClick={() => run('fetch', async () => {
                const ids = await bridge.discoverCompatibleModels(name.trim(), base.trim(), key.trim());
                setCatalog(ids);
                setModel(ids.includes(model) ? model : ids[0]);
              })}>{pending === 'fetch' ? (ar ? 'جاري الجلب…' : 'Fetching…') : (ar ? 'جلب النماذج' : 'Fetch models')}</button>
            </div>
            <button type="submit" disabled={!ready || !model.trim()} className={`${button} text-[var(--ac-gold)]`}>
              {ar ? 'حفظ المزود' : 'Save provider'}{catalog.length > 0 && ` (${catalog.length})`}
            </button>
          </fieldset>
        </form>
      )}
      {error && <p role="alert" className="text-[var(--ac-danger)]">{error}</p>}
      {notice && <p role="status" className="text-[var(--ac-success)]">{notice}</p>}
    </section>
  );
}
