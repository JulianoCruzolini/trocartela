fn main() {
    // Embute ícone, versão e manifesto no .exe.
    // Padrão: manifesto comum (roda de qualquer pasta, sem administrador).
    // TROCARTELA_UIACCESS=1: manifesto com uiAccess (setas dentro da miniatura; exige o .exe
    // assinado e instalado em "Arquivos de Programas", ver instalador/uiaccess).
    println!("cargo:rerun-if-env-changed=TROCARTELA_UIACCESS");
    let rc = if std::env::var("TROCARTELA_UIACCESS").is_ok() { "app.rc" } else { "app-comum.rc" };
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile(rc, embed_resource::NONE)
            .manifest_required()
            .expect("falha ao embutir os recursos");
    }
    for f in ["app.rc", "app-comum.rc", "versao.rc", "app.manifest", "app-comum.manifest", "assets/app.ico"] {
        println!("cargo:rerun-if-changed={f}");
    }
}
