//! Pont JNI. Une seule fonction, `call(commande, json, octets) -> octets`, pour que la frontière
//! entre Kotlin et Rust reste minuscule. Le premier octet de la réponse donne son type.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock},
};

use jni::{
    EnvUnowned, JavaVM,
    errors::ThrowRuntimeExAndDefault,
    jni_sig, jni_str,
    objects::{Global, JByteArray, JClass, JObject, JString, JValue},
};
use pocketmail_core::{
    Error, MailService, Result,
    compose::{Draft, File},
    crypto::issuers::{Issuers, Roots},
    model::*,
    privacy,
    rules::Rule,
    secrets::SecretStore,
    service::{Mark, new_id},
    watch::watch,
};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use tokio::{runtime::Runtime, sync::mpsc, task::JoinHandle};

const JSON: u8 = 0;
const BYTES: u8 = 1;
const ERROR: u8 = 2;
/// Limite usuelle des fournisseurs.
const MAX_FILES: usize = 25 << 20;

static BRIDGE: OnceLock<Bridge> = OnceLock::new();

struct Bridge {
    runtime: Runtime,
    service: Arc<MailService>,
    host: Arc<Host>,
    files: Mutex<HashMap<String, File>>,
    watchers: Mutex<Vec<JoinHandle<()>>>,
}

/// Objet Kotlin qui offre le coffre, le navigateur et reçoit les événements.
struct Host {
    vm: JavaVM,
    object: Global<JObject<'static>>,
}

fn jni_err(e: jni::errors::Error) -> Error {
    Error::Secrets(e.to_string())
}

impl Host {
    /// Appelle `host.ask(quoi, a, b)`.
    fn ask(&self, what: &str, a: &str, b: &str) -> Result<Option<String>> {
        self.vm
            .attach_current_thread(|env| {
                let args = [env.new_string(what)?, env.new_string(a)?, env.new_string(b)?];
                let out = env.call_method(
                    &self.object,
                    jni_str!("ask"),
                    jni_sig!((java.lang.String, java.lang.String, java.lang.String) -> java.lang.String),
                    &[
                        JValue::Object(&args[0]),
                        JValue::Object(&args[1]),
                        JValue::Object(&args[2]),
                    ],
                );
                if out.is_err() {
                    env.exception_clear();
                }
                let out = out?.l()?;
                if out.is_null() {
                    return Ok(None);
                }
                env.cast_local::<JString>(out)?.try_to_string(env).map(Some)
            })
            .map_err(jni_err)
    }
}

impl SecretStore for Host {
    fn get(&self, key: &str) -> Result<Option<String>> {
        self.ask("get", key, "")
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        self.ask("set", key, value).map(drop)
    }
    fn delete(&self, key: &str) -> Result<()> {
        self.ask("delete", key, "").map(drop)
    }
}

/// Autorités du téléphone, demandées à Kotlin au premier message S/MIME.
struct PhoneRoots {
    host: Arc<Host>,
    roots: OnceLock<Roots>,
}

impl Issuers for PhoneRoots {
    fn check(&self, leaf: &[u8], others: &[Vec<u8>], online: bool) -> Authority {
        let roots = self.roots.get_or_init(|| {
            let text = self.host.ask("roots", "", "").ok().flatten();
            Roots::from_base64(&text.unwrap_or_default())
        });
        roots.check(leaf, others, online)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Listing {
    sources: Vec<Source>,
    cursors: Option<Vec<Cursor>>,
    #[serde(default)]
    query: Query,
    limit: usize,
}

#[derive(Deserialize)]
struct Outgoing {
    draft: Draft,
    #[serde(default)]
    files: Vec<String>,
}

fn arg<T: DeserializeOwned>(v: &Value, name: &str) -> Result<T> {
    whole(v.get(name).cloned().unwrap_or(Value::Null))
}

fn whole<T: DeserializeOwned>(v: Value) -> Result<T> {
    serde_json::from_value(v).map_err(|e| Error::invalid(e.to_string()))
}

enum Reply {
    Json(Value),
    Bytes(Vec<u8>),
}

fn reply<T: serde::Serialize>(v: T) -> Result<Reply> {
    serde_json::to_value(v)
        .map(Reply::Json)
        .map_err(|e| Error::invalid(e.to_string()))
}

impl Bridge {
    fn files(&self) -> std::sync::MutexGuard<'_, HashMap<String, File>> {
        self.files.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn attached(&self, ids: &[String]) -> Result<Vec<File>> {
        let map = self.files();
        let files: Vec<File> = ids
            .iter()
            .map(|id| {
                map.get(id)
                    .map(|f| File {
                        name: f.name.clone(),
                        mime: f.mime.clone(),
                        data: f.data.clone(),
                    })
                    .ok_or_else(|| Error::NotFound("pièce jointe".into()))
            })
            .collect::<Result<_>>()?;
        if files.iter().map(|f| f.data.len()).sum::<usize>() > MAX_FILES {
            return Err(Error::invalid(
                "Les pièces jointes dépassent 25 Mo au total.",
            ));
        }
        Ok(files)
    }

    fn watch(&self, on: bool) {
        let mut tasks = self.watchers.lock().unwrap_or_else(|e| e.into_inner());
        tasks.drain(..).for_each(|t| t.abort());
        if !on {
            return;
        }
        let active = self.service.config.get().accounts;
        for a in active.into_iter().filter(|a| a.enabled) {
            let (service, host) = (self.service.clone(), self.host.clone());
            tasks.push(self.runtime.spawn(async move {
                let (tx, mut rx) = mpsc::unbounded_channel();
                tokio::join!(watch(service, a.id, tx), async {
                    while let Some(event) = rx.recv().await {
                        let text = serde_json::to_string(&event).unwrap_or_default();
                        let _ = host.ask("event", &text, "");
                    }
                });
            }));
        }
    }

    async fn dispatch(&self, cmd: &str, v: Value, blob: Vec<u8>) -> Result<Reply> {
        let s = &self.service;
        match cmd {
            "bootstrap" => {
                let mut config = s.config.get();
                config.keys.clear();
                reply(config)
            }
            "discover" => reply(s.discover(&arg::<String>(&v, "email")?).await?),
            "add_password_account" => reply(
                s.add_password_account(arg(&v, "account")?, arg(&v, "password")?)
                    .await?,
            ),
            "add_oauth_account" => {
                let open = |url: &str| self.host.ask("open", url, "").map(drop);
                reply(s.add_oauth_account(arg(&v, "account")?, open).await?)
            }
            "update_account" => reply(s.update_account(arg(&v, "account")?)?),
            "order_accounts" => reply(s.order_accounts(&arg::<Vec<String>>(&v, "ids")?)?),
            "remove_account" => reply(s.remove_account(&arg::<String>(&v, "id")?)?),
            "set_settings" => reply(s.set_settings(arg(&v, "settings")?)?),
            "set_google_secret" => reply(
                s.set_google_secret(&arg::<String>(&v, "client")?, &arg::<String>(&v, "secret")?)?,
            ),
            "set_rules" => reply(s.set_rules(arg::<Vec<Rule>>(&v, "rules")?)?),
            "folders" => reply(
                s.folders(&arg::<String>(&v, "account")?, arg(&v, "fresh")?)
                    .await?,
            ),
            "create_folder" => reply(
                s.create_folder(
                    &arg::<String>(&v, "account")?,
                    None,
                    &arg::<String>(&v, "name")?,
                )
                .await?,
            ),
            "rename_folder" => reply(
                s.rename_folder(
                    &arg::<String>(&v, "account")?,
                    &arg::<String>(&v, "path")?,
                    &arg::<String>(&v, "name")?,
                )
                .await?,
            ),
            "delete_folder" => reply(
                s.delete_folder(&arg::<String>(&v, "account")?, &arg::<String>(&v, "path")?)
                    .await?,
            ),
            "list" => {
                let l: Listing = whole(v)?;
                reply(s.list(l.sources, l.cursors, l.query, l.limit).await?)
            }
            "message" => reply(s.message(&arg(&v, "message")?, arg(&v, "images")?).await?),
            "attachment" => Ok(Reply::Bytes(
                s.attachment(&arg(&v, "message")?, &arg::<String>(&v, "part")?)
                    .await?,
            )),
            "mark" => reply(
                s.mark(
                    &arg::<Vec<MsgRef>>(&v, "messages")?,
                    &arg::<String>(&v, "flag")?,
                    arg(&v, "on")?,
                )
                .await?,
            ),
            "read_all" => reply(s.read_all(&arg::<Vec<Source>>(&v, "sources")?).await?),
            "move" => reply(
                s.move_messages(
                    &arg::<Vec<MsgRef>>(&v, "messages")?,
                    &arg::<String>(&v, "folder")?,
                )
                .await?,
            ),
            "move_to_role" => reply(
                s.move_to_role(&arg::<Vec<MsgRef>>(&v, "messages")?, arg(&v, "role")?)
                    .await?,
            ),
            "purge" => reply(s.purge(&arg::<Vec<MsgRef>>(&v, "messages")?).await?),
            "empty" => reply(
                s.empty(&arg::<String>(&v, "account")?, arg(&v, "role")?)
                    .await?,
            ),
            "suggest" => reply(s.suggest(&arg::<String>(&v, "text")?)),
            "arrivals" => {
                let source = Source {
                    account: arg(&v, "account")?,
                    folder: "INBOX".into(),
                };
                let after = Mark {
                    validity: arg::<Option<u32>>(&v, "validity")?.unwrap_or(0),
                    uid: arg(&v, "after")?,
                };
                let new = s.arrivals(&source, after).await?;
                reply(json!({
                    "top": new.top.uid, "validity": new.top.validity, "more": new.more,
                    "rows": new.rows, "problems": new.problems
                }))
            }
            "cached" => reply(s.cached(&arg::<Vec<Source>>(&v, "sources")?)),
            "undo_move" => reply(s.undo_move(&arg::<Vec<Moved>>(&v, "moved")?).await?),
            "senders" => reply(s.senders(&arg::<Vec<Source>>(&v, "sources")?).await?),
            "own_keys" => reply(s.own_keys()?),
            "contact_keys" => reply(s.config.get().keys),
            "create_key" => reply(s.create_key(&arg::<String>(&v, "email")?)?),
            "import_own_key" => reply(s.import_own_key(
                &arg::<String>(&v, "email")?,
                &blob,
                &arg::<String>(&v, "password")?,
            )?),
            "export_own_key" => Ok(Reply::Bytes(s.export_own_key(
                &arg::<String>(&v, "email")?,
                arg(&v, "scheme")?,
                arg::<Option<String>>(&v, "password")?.as_deref(),
            )?)),
            "remove_own_key" => {
                reply(s.remove_own_key(&arg::<String>(&v, "email")?, arg(&v, "scheme")?)?)
            }
            "import_contact_key" => reply(s.import_contact_key(&blob)?),
            "import_attached_key" => {
                let data = s
                    .attachment(&arg(&v, "message")?, &arg::<String>(&v, "part")?)
                    .await?;
                reply(s.import_contact_key(&data)?)
            }
            "answer_receipt" => reply(
                s.answer_receipt(&arg(&v, "message")?, arg(&v, "send")?)
                    .await?,
            ),
            "accept_key" => reply(s.accept_key(&arg(&v, "message")?).await?),
            "verify_contact_key" => reply(s.verify_contact_key(
                &arg::<String>(&v, "email")?,
                arg(&v, "scheme")?,
                arg(&v, "on")?,
            )?),
            "remove_contact_key" => {
                reply(s.remove_contact_key(&arg::<String>(&v, "email")?, arg(&v, "scheme")?)?)
            }
            "possible" => {
                reply(s.possible(&arg::<String>(&v, "from")?, &arg::<Vec<String>>(&v, "to")?)?)
            }
            "conversation" => reply(s.conversation(&arg(&v, "message")?).await?),
            "snooze" => reply(
                s.snooze(&arg::<Vec<MsgRef>>(&v, "messages")?, arg(&v, "at")?)
                    .await?,
            ),
            "schedule" => {
                let at = arg(&v, "at")?;
                let o: Outgoing = whole(v)?;
                let files = self.attached(&o.files)?;
                reply(s.schedule(&o.draft, files, at).await?)
            }
            "cancel_later" => reply(s.cancel_later(&arg::<String>(&v, "id")?).await?),
            "run_due" => {
                s.tidy();
                reply(s.run_due().await)
            }
            "unsubscribe" => reply(s.unsubscribe(&arg(&v, "message")?).await?),
            "check_update" => reply(s.check_update(&arg::<String>(&v, "current")?).await?),
            "download_update" => Ok(Reply::Bytes(s.download_update(&arg(&v, "package")?).await?)),
            "clean_url" => reply(privacy::clean_url(&arg::<String>(&v, "url")?)),
            "store_usage" => reply(s.store_usage()),
            "clear_store" => {
                s.clear_store();
                reply(())
            }
            "add_file" => {
                if blob.len() > MAX_FILES {
                    return Err(Error::invalid("Ce fichier dépasse 25 Mo."));
                }
                let id = new_id()?;
                let file = File {
                    name: arg(&v, "name")?,
                    mime: arg(&v, "mime")?,
                    data: blob,
                };
                self.files().insert(id.clone(), file);
                reply(id)
            }
            "release_files" => {
                let ids: Vec<String> = arg(&v, "ids")?;
                self.files().retain(|id, _| !ids.contains(id));
                reply(())
            }
            "send" => {
                let o: Outgoing = whole(v)?;
                let files = self.attached(&o.files)?;
                reply(s.send(&o.draft, files).await?)
            }
            "save_draft" => {
                let o: Outgoing = whole(v)?;
                let files = self.attached(&o.files)?;
                reply(s.save_draft(&o.draft, files).await?)
            }
            "export" => Ok(Reply::Bytes(s.export(&arg::<String>(&v, "password")?)?)),
            "mail_export" => reply(
                s.mail_export(
                    &arg::<String>(&v, "account")?,
                    &arg::<String>(&v, "password")?,
                )
                .await?,
            ),
            "import" => reply(s.import(&blob, &arg::<String>(&v, "password")?)?),
            "reset" => {
                s.reset_connections();
                reply(())
            }
            "watch" => {
                self.watch(arg(&v, "on")?);
                reply(())
            }
            _ => Err(Error::invalid(format!("commande inconnue : {cmd}"))),
        }
    }
}

fn pack(r: Result<Reply>) -> Vec<u8> {
    let (kind, body) = match r {
        Ok(Reply::Bytes(b)) => (BYTES, b),
        Ok(Reply::Json(v)) => (JSON, v.to_string().into_bytes()),
        Err(e) => (ERROR, serde_json::to_vec(&e).unwrap_or_default()),
    };
    let mut out = Vec::with_capacity(body.len() + 1);
    out.push(kind);
    out.extend(body);
    out
}

/// `Core.start(contexte, chemin de configuration, hôte)`, une fois par processus.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_pocket_mail_Core_start<'l>(
    mut env: EnvUnowned<'l>,
    _: JClass<'l>,
    _context: JObject<'l>,
    config: JString<'l>,
    host: JObject<'l>,
) -> JByteArray<'l> {
    env.with_env(|env| -> jni::errors::Result<_> {
        if BRIDGE.get().is_some() {
            return env.byte_array_from_slice(&pack(reply(())));
        }
        #[cfg(target_os = "android")]
        rustls_platform_verifier::android::init_with_env(env, _context)?;
        let host = Arc::new(Host {
            vm: env.get_java_vm()?,
            object: env.new_global_ref(host)?,
        });
        let path = config.try_to_string(env)?;
        let opened = (|| -> Result<Reply> {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()?;
            let store = std::path::Path::new(&path).with_file_name("mails");
            let issuers = Arc::new(PhoneRoots {
                host: host.clone(),
                roots: OnceLock::new(),
            });
            let service = Arc::new(
                MailService::open(path, host.clone())?
                    .with_store(store)
                    .with_issuers(issuers),
            );
            let _ = BRIDGE.set(Bridge {
                runtime,
                service,
                host,
                files: Mutex::default(),
                watchers: Mutex::default(),
            });
            reply(())
        })();
        env.byte_array_from_slice(&pack(opened))
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

/// `Core.call(commande, json, octets)` : bloque le fil appelant, jamais celui de l'interface.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_pocket_mail_Core_call<'l>(
    mut env: EnvUnowned<'l>,
    _: JClass<'l>,
    cmd: JString<'l>,
    args: JByteArray<'l>,
    blob: JByteArray<'l>,
) -> JByteArray<'l> {
    env.with_env(|env| -> jni::errors::Result<_> {
        let cmd = cmd.try_to_string(env)?;
        let args = env.convert_byte_array(args)?;
        let blob = env.convert_byte_array(blob)?;
        let result = match BRIDGE.get() {
            None => Err(Error::invalid("Cœur non démarré.")),
            Some(b) => serde_json::from_slice(&args)
                .map_err(|e| Error::invalid(e.to_string()))
                .and_then(|v| b.runtime.block_on(b.dispatch(&cmd, v, blob))),
        };
        env.byte_array_from_slice(&pack(result))
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}
