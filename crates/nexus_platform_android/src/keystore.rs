//! The Android Keystore through JNI. Not exercised on a device yet (see the crate shortcut note): it fails closed, every
//! error is a `PlatformError` and nothing is stored in the clear.

use jni::objects::{JByteArray, JObject, JValue};
use jni::{AttachGuard, JavaVM};
use nexus_platform::PlatformError;

use crate::Sealer;

const PROVIDER: &str = "AndroidKeyStore";
const ENCRYPT: i32 = 1;
const DECRYPT: i32 = 2;
const IV_LEN: usize = 12;

pub struct Keystore {
    alias: &'static str,
}

fn err(e: impl std::fmt::Display) -> PlatformError {
    log::error!("keystore: {e}");
    PlatformError(format!("keystore: {e}"))
}

impl Keystore {
    pub fn new(alias: &'static str) -> Self {
        Self { alias }
    }

    fn with_env<T>(
        &self,
        f: impl FnOnce(&mut AttachGuard) -> jni::errors::Result<T>,
    ) -> Result<T, PlatformError> {
        let ctx = ndk_context::android_context();
        // SAFETY: the pointer is the process's JavaVM, set by android-activity before `android_main`.
        let vm = unsafe { JavaVM::from_raw(ctx.vm().cast()) }.map_err(err)?;
        let mut env = vm.attach_current_thread().map_err(err)?;
        let out = f(&mut env);
        if out.is_err() {
            let _ = env.exception_clear(); // a pending Java exception would poison the next call
        }
        out.map_err(err)
    }

    /// The AES key, made on first use. It is a handle: its bytes stay in the Keystore.
    fn key<'a>(&self, env: &mut AttachGuard<'a>) -> jni::errors::Result<JObject<'a>> {
        let provider = env.new_string(PROVIDER)?;
        let ks = env
            .call_static_method(
                "java/security/KeyStore",
                "getInstance",
                "(Ljava/lang/String;)Ljava/security/KeyStore;",
                &[JValue::Object(&provider)],
            )?
            .l()?;
        env.call_method(&ks, "load", "(Ljava/security/KeyStore$LoadStoreParameter;)V", &[JValue::Object(&JObject::null())])?;
        let alias = env.new_string(self.alias)?;
        let have = env
            .call_method(&ks, "containsAlias", "(Ljava/lang/String;)Z", &[JValue::Object(&alias)])?
            .z()?;
        if !have {
            let algo = env.new_string("AES")?;
            let keygen = env
                .call_static_method(
                    "javax/crypto/KeyGenerator",
                    "getInstance",
                    "(Ljava/lang/String;Ljava/lang/String;)Ljavax/crypto/KeyGenerator;",
                    &[JValue::Object(&algo), JValue::Object(&provider)],
                )?
                .l()?;
            let builder = env.new_object(
                "android/security/keystore/KeyGenParameterSpec$Builder",
                "(Ljava/lang/String;I)V",
                &[JValue::Object(&alias), JValue::Int(ENCRYPT | DECRYPT)],
            )?;
            let one = |env: &mut AttachGuard<'a>, s: &str| -> jni::errors::Result<JObject<'a>> {
                let s = env.new_string(s)?;
                let arr = env.new_object_array(1, "java/lang/String", s)?;
                Ok(arr.into())
            };
            let gcm = one(env, "GCM")?;
            let b = env
                .call_method(&builder, "setBlockModes", "([Ljava/lang/String;)Landroid/security/keystore/KeyGenParameterSpec$Builder;", &[JValue::Object(&gcm)])?
                .l()?;
            let none = one(env, "NoPadding")?;
            let b = env
                .call_method(&b, "setEncryptionPaddings", "([Ljava/lang/String;)Landroid/security/keystore/KeyGenParameterSpec$Builder;", &[JValue::Object(&none)])?
                .l()?;
            let b = env
                .call_method(&b, "setKeySize", "(I)Landroid/security/keystore/KeyGenParameterSpec$Builder;", &[JValue::Int(256)])?
                .l()?;
            let spec = env
                .call_method(&b, "build", "()Landroid/security/keystore/KeyGenParameterSpec;", &[])?
                .l()?;
            env.call_method(&keygen, "init", "(Ljava/security/spec/AlgorithmParameterSpec;)V", &[JValue::Object(&spec)])?;
            env.call_method(&keygen, "generateKey", "()Ljavax/crypto/SecretKey;", &[])?;
        }
        env.call_method(&ks, "getKey", "(Ljava/lang/String;[C)Ljava/security/Key;", &[JValue::Object(&alias), JValue::Object(&JObject::null())])?
            .l()
    }

    fn cipher<'a>(env: &mut AttachGuard<'a>) -> jni::errors::Result<JObject<'a>> {
        let t = env.new_string("AES/GCM/NoPadding")?;
        env.call_static_method("javax/crypto/Cipher", "getInstance", "(Ljava/lang/String;)Ljavax/crypto/Cipher;", &[JValue::Object(&t)])?
            .l()
    }
}

impl Sealer for Keystore {
    fn seal(&self, plain: &[u8]) -> Result<Vec<u8>, PlatformError> {
        self.with_env(|env| {
            let key = self.key(env)?;
            let cipher = Self::cipher(env)?;
            env.call_method(&cipher, "init", "(ILjava/security/Key;)V", &[JValue::Int(ENCRYPT), JValue::Object(&key)])?;
            let iv: JByteArray = env.call_method(&cipher, "getIV", "()[B", &[])?.l()?.into();
            let mut out = env.convert_byte_array(&iv)?;
            let input = env.byte_array_from_slice(plain)?;
            let sealed: JByteArray = env.call_method(&cipher, "doFinal", "([B)[B", &[JValue::Object(&input)])?.l()?.into();
            out.extend(env.convert_byte_array(&sealed)?);
            Ok(out)
        })
    }

    fn open(&self, sealed: &[u8]) -> Result<Vec<u8>, PlatformError> {
        if sealed.len() <= IV_LEN {
            return Err(err("sealed value too short"));
        }
        let (iv, body) = sealed.split_at(IV_LEN);
        self.with_env(|env| {
            let key = self.key(env)?;
            let cipher = Self::cipher(env)?;
            let iv = env.byte_array_from_slice(iv)?;
            let spec = env.new_object("javax/crypto/spec/GCMParameterSpec", "(I[B)V", &[JValue::Int(128), JValue::Object(&iv)])?;
            env.call_method(&cipher, "init", "(ILjava/security/Key;Ljava/security/spec/AlgorithmParameterSpec;)V", &[JValue::Int(DECRYPT), JValue::Object(&key), JValue::Object(&spec)])?;
            let input = env.byte_array_from_slice(body)?;
            let plain: JByteArray = env.call_method(&cipher, "doFinal", "([B)[B", &[JValue::Object(&input)])?.l()?.into();
            env.convert_byte_array(&plain)
        })
    }
}
