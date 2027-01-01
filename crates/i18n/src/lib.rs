#![forbid(unsafe_code)]

use std::sync::{Arc, OnceLock};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Language {
    #[default]
    English,
    PortugueseBrazil,
    Ithkuil,
}

impl Language {
    pub const ALL: [Self; 3] = [Self::English, Self::PortugueseBrazil, Self::Ithkuil];

    pub fn from_tag(tag: &str) -> Option<Self> {
        if tag.eq_ignore_ascii_case("en") || tag.eq_ignore_ascii_case("en-us") {
            Some(Self::English)
        } else if tag.eq_ignore_ascii_case("pt-br") || tag.eq_ignore_ascii_case("pt") {
            Some(Self::PortugueseBrazil)
        } else if tag.eq_ignore_ascii_case("art-x-ithkuil") {
            Some(Self::Ithkuil)
        } else {
            None
        }
    }

    pub const fn tag(self) -> &'static str {
        match self {
            Self::English => "en",
            Self::PortugueseBrazil => "pt-BR",
            Self::Ithkuil => "art-x-ithkuil",
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::English => "English",
            Self::PortugueseBrazil => "Português (Brasil)",
            Self::Ithkuil => "New Ithkuil (TNIL)",
        }
    }

    pub const fn catalog(self) -> &'static Catalog {
        match self {
            Self::English => &ENGLISH,
            Self::PortugueseBrazil => &PORTUGUESE,
            Self::Ithkuil => &ITHKUIL,
        }
    }
}

pub struct Catalog {
    pub language: Language,
    entries: [&'static str; Token::ALL.len()],
}

impl Catalog {
    #[inline]
    pub fn get(&self, token: Token) -> &'static str {
        self.entries[token as usize]
    }
}

macro_rules! messages {
    ($($token:ident => ($english:literal, $portuguese:literal, $ithkuil:expr)),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[repr(usize)]
        pub enum Token {
            $($token),+
        }

        impl Token {
            pub const ALL: &'static [Self] = &[$(Self::$token),+];

            #[inline]
            pub fn text(self) -> &'static str {
                catalog().get(self)
            }
        }

        static ENGLISH: Catalog = Catalog {
            language: Language::English,
            entries: [$($english),+],
        };

        static PORTUGUESE: Catalog = Catalog {
            language: Language::PortugueseBrazil,
            entries: [$($portuguese),+],
        };

        static ITHKUIL: Catalog = Catalog {
            language: Language::Ithkuil,
            entries: [$(match $ithkuil {
                Some(text) => text,
                None => $english,
            }),+],
        };
    };
}

messages! {
    UiFindOrgan => ("Find by name, address or UID", "Buscar por nome, endereço ou UID", None),
    UiNoOrganResults => ("No matching Organs", "Nenhum Organ encontrado", None),
    UiClearSearch => ("Clear search", "Limpar busca", None),
    UiOrganLogin => ("Login available", "Acesso disponível", None),
    UiOrganSyncBoth => ("Two-way sync", "Sincronização nos dois sentidos", None),
    UiOrganSendOnly => ("Send only", "Somente envio", None),
    UiOrganReceiveOnly => ("Receive only", "Somente recebimento", None),
    UiOrganSyncOff => ("Sync off", "Sincronização desativada", None),
    UiOrganQueued => ("queued", "na fila", None),
    UiOrganReload => ("Reload", "Recarregar", None),
    UiOrganReplaceDraft => ("Replace the draft on this page with saved settings?", "Substituir o rascunho desta página pelos ajustes salvos?", None),
    UiOrganReloadSettings => ("Reload saved settings", "Recarregar ajustes salvos", None),
    UiOrganChanged => ("Saved data changed. Reload replaces this draft.", "Os dados salvos mudaram. Recarregar substitui este rascunho.", None),
    UiOrganAddressChanged => ("The address changed. Review it again.", "O endereço mudou. Confira novamente.", None),
    UiOrganOverride => ("Replace this saved address with your draft?", "Substituir este endereço salvo pelo seu rascunho?", None),
    UiOrganDiscard => ("Delete this Organ Record?", "Apagar o Record deste Organ?", None),
    UiOrganDraft => ("Your draft", "Seu rascunho", None),
    UiOrganSaveDetails => ("Save details", "Detalhes da gravação", None),
    UiOrganSaved => ("Address saved", "Endereço salvo", None),
    UiOrganDeleted => ("Address deleted", "Endereço apagado", None),
    UiOrganMissing => ("This Organ is no longer in the list.", "Este Organ não está mais na lista.", None),
    UiOrganContactRemoved => ("This Organ is no longer paired.", "Este Organ não está mais pareado.", None),
    UiOrganNoPairing => ("Pairing code unavailable", "Código de pareamento indisponível", None),
    UiOrganOwnerIdentity => ("Compare or recover Organ owner identity", "Comparar ou recuperar a identidade do proprietário do Organ", None),
    UiSyncPages => ("Sync menu", "Páginas de sincronização", None),
    UiSyncAdd => ("Add sync", "Adicionar sincronização", None),
    UiSyncPersonalFolder => ("Personal folder", "Pasta pessoal", None),
    UiSyncNewFolder => ("New folder sync", "Nova sincronização de pasta", None),
    UiSyncNewPlugin => ("New plugin sync", "Nova sincronização de plugin", None),
    UiSyncDetails => ("Sync details", "Detalhes da sincronização", None),
    UiSyncEdit => ("Edit sync", "Editar sincronização", None),
    UiSyncRemove => ("Remove sync", "Remover sincronização", None),
    UiSyncGeneral => ("General settings", "Ajustes gerais", None),
    UiSyncActivityPage => ("Sync activity", "Atividade de sincronização", None),
    UiSyncSources => ("Sources", "Fontes", None),
    UiSyncFileExchange => ("File exchange", "Troca de arquivos", None),
    UiSyncOffers => ("Pending offers", "Ofertas pendentes", None),
    UiSyncPlugins => ("Plugins", "Plugins", None),
    UiSyncSharedWorkspaces => ("Shared workspaces", "Áreas de trabalho compartilhadas", None),
    UiSyncConfirmRemoval => ("Confirm removal", "Confirmar remoção", None),
    UiSyncStaleRemoval => ("This sync changed. Go back and review it before removing it.", "Esta sincronização mudou. Volte e revise antes de remover.", None),
    UiSyncEmpty => ("No syncs yet. Choose Add sync to connect a folder or plugin.", "Nenhuma sincronização ainda. Escolha Adicionar sincronização para conectar uma pasta ou um plugin.", None),
    UiSyncEmptyFolders => ("No syncs yet. Choose Add sync to connect a folder.", "Nenhuma sincronização ainda. Escolha Adicionar sincronização para conectar uma pasta.", None),
    UiSyncAllPersonalRecords => ("All personal Records", "Todos os Records pessoais", None),
    UiSyncAllOriginRecords => ("All Records with this file origin", "Todos os Records com esta origem de arquivo", None),
    UiSyncRecordsToExport => ("Records to export", "Records para exportar", None),
    UiSyncExportProtein => ("Export Protein", "Protein de exportação", None),
    UiSyncFileOrigin => ("File origin (optional)", "Origem dos arquivos (opcional)", None),
    UiSyncOriginHelp => ("Use a permanent ID such as institute, or leave blank to generate one. Records with this origin belong to this sync.", "Use um identificador permanente, como instituto, ou deixe em branco para gerar um. Records dessa origem pertencem a esta sincronização.", None),
    UiSyncFolderOnComputer => ("Folder on this computer", "Pasta neste computador", None),
    UiSyncChooseFolder => ("Choose folder…", "Escolher pasta…", None),
    UiSyncDirectory => ("Sync directory", "Pasta de sincronização", None),
    UiSyncDirectoryTip => ("Choose a folder to read and write files", "Escolha uma pasta para ler e gravar arquivos", None),
    UiSyncFormat => ("File format", "Formato dos arquivos", None),
    UiSyncLinguaFormat => ("Lingua (.lingua) · includes subfolders", "Lingua (.lingua) · inclui subpastas", None),
    UiSyncInterval => ("Check interval (seconds)", "Intervalo de verificação (segundos)", None),
    UiSyncTwoWayWarning => ("Sync runs both ways. Editing or deleting a synced file or Record can change or delete its counterpart.", "A sincronização é bidirecional. Alterar ou apagar um arquivo ou Record sincronizado pode alterar ou apagar o item correspondente.", None),
    UiSyncCreateAndStart => ("Create and start", "Criar e iniciar", None),
    UiSyncSaveChanges => ("Save changes", "Salvar alterações", None),
    UiSyncSaveAndStayPaused => ("Save and stay paused", "Salvar e manter em pausa", None),
    UiSyncCreatePaused => ("Create paused", "Criar em pausa", None),
    UiSyncInvalidName => ("Enter a name of up to 128 bytes", "Digite um nome de até 128 bytes", None),
    UiSyncMissingFolder => ("Choose a sync folder", "Escolha uma pasta para sincronizar", None),
    UiSyncInvalidInterval => ("Choose an interval between 1 and 86400 seconds", "Escolha um intervalo entre 1 e 86400 segundos", None),
    UiSyncInvalidOrigin => ("Choose an origin starting with a lowercase letter. Use lowercase letters, digits and hyphens. Personal is reserved.", "Escolha uma origem que comece com uma letra minúscula. Use letras minúsculas, números e hífens. O nome personal é reservado.", None),
    UiSyncActivity => ("Activity", "Atividade", None),
    UiSyncReload => ("Reload syncs", "Recarregar sincronizações", None),
    UiSyncRecordsAndFolders => ("Records and folders", "Records e pastas", None),
    UiSyncFolderHelp => ("Both folder types sync edits and deletions in both directions. Choose Lingua or Markdown during setup.", "Os dois tipos de pasta sincronizam edições e exclusões nos dois sentidos. Escolha Lingua ou Markdown ao configurar.", None),
    UiSyncNamedFolder => ("Named folder", "Pasta nomeada", None),
    UiSyncNamedFolderHelp => ("Give a project its own file origin and folder. Create one sync for each separate folder.", "Defina a origem dos arquivos e a pasta do projeto. Crie uma sincronização para cada pasta.", None),
    UiSyncCheckingPersonal => ("Checking personal folder…", "Verificando a pasta pessoal…", None),
    UiSyncExistingPersonal => ("One folder for personal Records is already configured. Open it to change its settings.", "Uma pasta de Records pessoais já está configurada. Abra a pasta para alterar os ajustes.", None),
    UiSyncPersonalHelp => ("Sync Records with the personal file origin. You can have one personal folder.", "Sincronize Records com a origem pessoal. Você pode ter uma pasta pessoal.", None),
    UiSyncPluginSyncs => ("Plugin syncs", "Sincronizações de plugins", None),
    UiSyncPluginBoth => ("Receive, publish or sync both ways", "Receba, publique ou sincronize nos dois sentidos", None),
    UiSyncPluginIncoming => ("Receive Records from this plugin", "Receba Records deste plugin", None),
    UiSyncPluginOutgoing => ("Publish selected Records to this plugin", "Publique os Records selecionados neste plugin", None),
    UiSyncCheckingPlugins => ("Checking installed plugins…", "Verificando os plugins instalados…", None),
    UiSyncNoPlugins => ("No enabled plugins provide syncs.", "Nenhum plugin ativo oferece sincronização.", None),
    UiSyncManagePlugins => ("Manage plugins", "Gerenciar plugins", None),
    UiSyncUnavailable => ("This sync is no longer available.", "Esta sincronização não está mais disponível.", None),
    UiSyncRemovePersonalWarning => ("Remove the personal folder settings. Existing Records and files will stay where they are.", "Remova os ajustes da pasta pessoal. Os Records e arquivos existentes permanecem onde estão.", None),
    UiSyncRemoveFolderWarning => ("Existing Records and files will stay where they are. This file origin cannot be reused. Pause instead if you plan to resume.", "Os Records e arquivos existentes permanecem onde estão. A origem não poderá ser reutilizada. Pause a sincronização se pretende retomá-la.", None),
    UiSyncRemovePluginWarning => ("Remove this connection and its delivery queue. Existing Records and previously published data will remain.", "Remova esta conexão e sua fila de entregas. Os Records existentes e os dados já publicados serão mantidos.", None),
    UiOrganOverview => ("Organ overview", "Visão geral dos Organs", None),
    UiNearbyCells => ("Nearby Cells", "Cells próximas", None),
    UiAddContact => ("Pair Organ", "Parear Organ", None),
    UiRegisterOrgan => ("Register Organ", "Registrar Organ", None),
    UiLocalSettings => ("Local settings", "Ajustes locais", None),
    UiMyDevices => ("My devices", "Meus dispositivos", None),
    UiMail => ("Mail", "Correio", None),
    UiPublicProfile => ("Public profile", "Perfil público", None),
    UiConnectByUid => ("Connect by UID", "Conectar por UID", None),
    UiXenoNewThread => ("New thread", "Nova conversa", None),
    UiXenoThreads => ("Threads", "Conversas", None),
    UiXenoAdvanced => ("Advanced", "Avançado", None),
    UiXenoSections => ("Sections", "Seções", None),
    UiXenoNewFiote => ("New Fiote", "Novo Fiote", None),
    UiXenoGroupBy => ("Group by", "Agrupar por", None),
    UiXenoState => ("State", "Estado", None),
    UiXenoActorName => ("Actor", "Ator", None),
    UiXenoGroupGuard => ("Organ must precede Actor", "Organ deve vir antes de Ator", None),
    UiXenoClearGroups => ("Clear grouping", "Remover agrupamento", None),
    UiXenoPin => ("Pin", "Fixar", None),
    UiXenoUnpin => ("Unpin", "Desafixar", None),
    UiXenoCopyKey => ("Copy public key", "Copiar chave pública", None),
    UiXenoCopyCode => ("Copy pairing code", "Copiar código de pareamento", None),
    UiXenoCopyUid => ("Copy Organ UID", "Copiar UID do Organ", None),
    UiXenoRemove => ("Remove Organ", "Remover Organ", None),
    UiXenoNoRole => ("No default Role", "Sem função padrão", None),
    UiXenoSaveRole => ("Save default Role", "Salvar função padrão", None),
    UiXenoApplyRole => ("Applies to current and future Actors of this Organ. Direct Roles remain in place.", "Vale para os atores atuais e futuros deste Organ. As funções diretas continuam em vigor.", None),
    UiXenoManage => ("Manage Fiotes", "Gerenciar Fiotes", None),
    UiXenoNoFiotes => ("No visible Fiotes", "Nenhum Fiote visível", None),
    UiXenoNoThreads => ("No visible threads", "Nenhuma conversa visível", None),
    UiXenoNoNearby => ("No nearby Cells found.", "Nenhuma Cell próxima encontrada.", None),
    UiXenoAI => ("AI", "IA", None),
    UiXenoGroup => ("Group threads", "Agrupar conversas", None),
    UiXenoParticipants => ("Participants", "Participantes", None),
    UiXenoSearchActors => ("Search Actors", "Buscar atores", None),
    UiXenoSearchRoles => ("Search Roles", "Buscar funções", None),
    UiXenoSearchAi => ("Search AI", "Buscar na IA", None),
    UiXenoSearchSettings => ("Search settings", "Buscar ajustes", None),
    UiXenoSearchAdvanced => ("Search Advanced", "Buscar em Avançado", None),
    UiXenoSearchPermissions => ("Search permissions", "Buscar permissões", None),
    UiXenoAssignedTo => ("Assigned to", "Atribuída a", None),
    UiXenoRecordPolicy => ("Record policy", "Política de Records", None),
    UiXenoRolesUnavailable => ("Roles unavailable", "Funções indisponíveis", None),
    UiXenoLoadingRoles => ("Loading Roles…", "Carregando funções…", None),
    UiXenoNoMatchingRoles => ("No matching Roles", "Nenhuma função encontrada", None),
    UiXenoNoMatchingPermissions => ("No matching permissions", "Nenhuma permissão encontrada", None),
    UiXenoReadOnly => ("Read only", "Somente leitura", None),
    UiXenoGranted => ("granted", "concedidas", None),
    UiXenoNewRole => ("New Role", "Nova função", None),
    UiXenoUser => ("User", "Usuário", None),
    UiXenoEditOrgan => ("Edit Organ", "Editar Organ", None),
    UiXenoInThisThread => ("In this thread", "Nesta conversa", None),
    UiXenoWhenMentioned => ("When mentioned", "Quando mencionado", None),
    UiXenoAlways => ("Always", "Sempre", None),
    UiXenoPrepareOrganAction => ("Prepare Organ action", "Preparar ação do Organ", None),
    UiXenoPrepareRoleAction => ("Prepare Role action", "Preparar ação da função", None),
    UiXenoSearch => ("Search Organs", "Buscar Organs", None),
    UiXenoActor => ("Add Actor", "Adicionar Ator", None),
    UiXenoOrgan => ("Add Organ", "Adicionar Organ", None),
    UiXenoNewUser => ("New user", "Novo usuário", None),
    UiXenoDefaultRole => ("Default Role", "Função padrão", None),
    UiXenoProfile => ("User profile", "Perfil de usuário", None),
    UiAboutOrganCastle => ("About Xeno", "Sobre o Xeno", None),
    UiOrganDetails => ("Organ details", "Detalhes do Organ", None),
    UiIdentityAndPairing => ("Identity and pairing", "Identidade e pareamento", None),
    UiLoginAccess => ("Login access", "Acesso por login", None),
    UiSyncAndDelivery => ("Sync and delivery", "Sincronização e entrega", None),
    UiRecordSharing => ("Record sharing", "Compartilhamento de Records", None),
    UiFileSync => ("File Sync", "Sincronização de arquivos", None),
    UiPages => ("Pages", "Páginas", None),
    UiOrganPages => ("Organ tools", "Ferramentas do Organ", None),
    UiNearby => ("Nearby", "Por perto", None),
    UiAddress => ("Address", "Endereço", None),
    UiPairingCode => ("Pairing code", "Código de pareamento", None),
    UiReadQrImage => ("Read QR image", "Ler imagem QR", None),
    UiScanWithCamera => ("Scan with camera", "Usar câmera", None),
    UiListCameras => ("List cameras", "Listar câmeras", None),
    UiNoCamerasFound => ("No cameras found. Enter a number or read a QR image.", "Nenhuma câmera encontrada. Digite um número ou leia uma imagem QR.", None),
    UiCameraNumber => ("Camera number", "Número da câmera", None),
    UiScan => ("Scan", "Escanear", None),
    UiLocalContactName => ("Local Organ name", "Nome local do Organ", None),
    UiOnlyAddACodeFromSomeoneYouTrust => ("Only add a code from someone you trust.", "Use apenas um código de alguém de confiança.", None),
    UiAddKnownContact => ("Confirm pairing", "Confirmar pareamento", None),
    UiPasteAPairingCodeOrReadAQrCode => ("Paste a pairing code or read a QR code.", "Cole um código de pareamento ou leia um código QR.", None),
    UiEnterALocalContactName => ("Enter a local Organ name.", "Digite o nome local do Organ.", None),
    UiEnterACameraNumber => ("Enter a camera number.", "Digite o número da câmera.", None),
    UiScanCancelled => ("Scan cancelled.", "Leitura cancelada.", None),
    UiCodeEditedDuringScanKeptYourDraft => ("Code edited during scan. Kept your draft.", "O código mudou durante a leitura. Seu rascunho foi mantido.", None),
    UiNoCodeFoundTryAnotherImage => ("No code found. Try another image.", "Nenhum código encontrado. Tente outra imagem.", None),
    UiCodeFilledReviewBeforeSubmitting => ("Code filled. Review before submitting.", "Código preenchido. Revise antes de enviar.", None),
    UiSaveOrgan => ("Save Organ", "Salvar Organ", None),
    UiDeleteOrgan => ("Delete Organ", "Excluir Organ", None),
    UiEnterAnOrganName => ("Enter an Organ name.", "Digite o nome do Organ.", None),
    UiEnterAnAddress => ("Enter an address.", "Digite um endereço.", None),
    UiSaveAnAddressWithoutPairingOrGrantingAcc => ("Save an address without pairing or granting access.", "Salve um endereço sem parear nem conceder acesso.", None),
    UiOpenRegisteredOrgan => ("Open registered Organ", "Abrir Organ registrado", None),
    UiBackToOverview => ("Back to overview", "Voltar à visão geral", None),
    UiLoadingOrgans => ("Loading Organs…", "Carregando Organs…", None),
    UiSetUpDevices => ("Set up devices", "Configurar dispositivos", None),
    UiThisCell => ("This Cell", "Esta Cell", None),
    Ui1Device => ("1 device", "1 dispositivo", None),
    UiDevices => ("devices", "dispositivos", None),
    UiRegisteredAddress => ("Registered address", "Endereço registrado", None),
    UiAddressOnly => ("Address only", "Só endereço", None),
    UiLocalOrganConnected => ("Local Organ connected", "Organ local conectado", None),
    UiConnecting => ("Connecting…", "Conectando…", None),
    UiDisconnected => ("Disconnected", "Desconectado", None),
    UiReconnect => ("Reconnect", "Reconectar", None),
    UiBlocked => ("Blocked", "Bloqueado", None),
    UiPending => ("Pending", "Pendente", None),
    UiUnverified => ("Unverified", "Não verificado", None),
    UiKnown => ("Known", "Conhecido", None),
    UiDeviceEnrolment => ("Device enrolment", "Vincular dispositivo", None),
    UiAutomationOnThisCell => ("Automation on this Cell", "Automação nesta Cell", None),
    UiRootKeyBackup => ("Root key backup", "Backup da chave raiz", None),
    UiCarriersAndPickupPoints => ("Carriers and pickup points", "Transportadores e pontos de coleta", None),
    UiCarryingRequests => ("Carrying requests", "Pedidos de transporte", None),
    UiOutgoingCopies => ("Outgoing copies", "Cópias de saída", None),
    UiMyAnnouncements => ("My announcements", "Meus anúncios", None),
    UiAskContactsAndSavedSearches => ("Ask Organs and saved searches", "Consultar Organs e buscas salvas", None),
    UiRequestsAndPrivateConversations => ("Requests and private conversations", "Pedidos e conversas privadas", None),
    UiFindAnnouncements => ("Find announcements", "Buscar anúncios", None),
    UiSavedSearches => ("Saved searches", "Buscas salvas", None),
    UiAskContacts => ("Ask Organs", "Consultar Organs", None),
    UiRefreshRequests => ("Refresh requests", "Atualizar pedidos", None),
    UiRefreshSearchSettings => ("Refresh search settings", "Atualizar configurações de busca", None),
    UiRefreshServersAndServices => ("Refresh servers and services", "Atualizar servidores e serviços", None),
    UiRefreshMyPostsAndServices => ("Refresh My posts and services", "Atualizar meus anúncios e serviços", None),
    UiRefreshPublicProfile => ("Refresh public profile", "Atualizar perfil público", None),
    UiDeviceRoster => ("Device roster", "Lista de dispositivos", None),
    UiSearchDiscovery => ("Search discovery", "Buscar anúncios", None),
    UiWordsToFind => ("Words to find", "Termos de busca", None),
    UiAnnouncementType => ("Announcement type", "Tipo de anúncio", None),
    UiAllTypes => ("All types", "Todos os tipos", None),
    UiNeeds => ("Needs", "Necessidades", None),
    UiContributions => ("Contributions", "Contribuições", None),
    UiConceptOptional => ("Concept (optional)", "Conceito (opcional)", None),
    UiUnitOptional => ("Unit (optional)", "Unidade (opcional)", None),
    UiDeclaredCityRegionOptional => ("Declared city/region (optional)", "Cidade ou região declarada (opcional)", None),
    UiLanguageOptional => ("Language (optional)", "Idioma (opcional)", None),
    UiChosenDirectoryEndpointIdsTheseServicesS => ("Chosen directory endpoint IDs (these services see your query)", "IDs dos diretórios escolhidos (esses serviços veem a consulta)", None),
    UiLeaveDirectoryIdsBlankForALocalSearchSel => ("Leave directory IDs blank for a local search. Selected services receive your query.", "Para uma busca local, deixe os IDs de diretório em branco. Os serviços escolhidos recebem sua consulta.", None),
    UiSavedSearchesAndNotificationSettings => ("Saved searches and notification settings", "Buscas salvas e configurações de notificação", None),
    UiManagingSavedSearchesRequiresLocalOrganM => ("Managing saved searches requires local Organ management access.", "É preciso ter acesso local de gestão do Organ para gerenciar buscas salvas.", None),
    UiSaveAnnouncementDraft => ("Save announcement draft", "Salvar rascunho do anúncio", None),
    UiShortAnnouncement => ("Short announcement", "Anúncio breve", None),
    UiExistingRecordReference => ("Existing Record reference", "Referência de Record existente", None),
    UiWhatAreYouPosting => ("What are you posting?", "O que você está publicando?", None),
    UiPublicIdentity => ("Public identity", "Identidade pública", None),
    UiNewAnnouncement => ("New announcement", "Novo anúncio", None),
    UiServerAndPrivacy => ("Server and privacy", "Servidor e privacidade", None),
    UiMailActivity => ("Mail activity", "Atividade do correio", None),
    UiSavedMessages => ("Saved messages", "Mensagens salvas", None),
    UiCheckSavedMessageRecovery => ("Check saved message recovery", "Verificar recuperação de mensagens", None),
    UiRetryRecovery => ("Retry recovery", "Tentar recuperar", None),
    UiImportedLocally => ("Imported locally", "Importadas localmente", None),
    UiAttempts => ("Attempts", "Tentativas", None),
    UiQuarantined => ("Quarantined", "Em quarentena", None),
    UiExpired => ("Expired", "Expirada", None),
    UiNoSavedMessagesWaitingForRecovery => ("No saved messages waiting for recovery", "Nenhuma mensagem salva aguardando recuperação", None),
    UiRecoveryStatusUnavailable => ("Recovery status unavailable", "Estado da recuperação indisponível", None),
    UiChooseAnOrgan => ("Choose an Organ", "Escolher um Organ", None),
    UiRefreshCarriedMail => ("Refresh carried mail", "Atualizar mensagens transportadas", None),
    UiRefreshPickupPoints => ("Refresh pickup points", "Atualizar pontos de coleta", None),
    UiRefreshOutgoingMail => ("Refresh outgoing mail", "Atualizar caixa de saída", None),
    UiCollectMailNow => ("Collect mail now", "Coletar mensagens agora", None),
    UiSaveMailboxCopyPolicy => ("Save mailbox copy policy", "Salvar política de cópias", None),
    UiOfferToCarryMail => ("Offer to carry mail", "Oferecer transporte de mensagens", None),
    UiAskThemToCarryMail => ("Ask them to carry mail", "Pedir transporte de mensagens", None),
    UiAddPickupPoint => ("Add pickup point", "Adicionar ponto de coleta", None),
    UiSendMailNow => ("Send mail now", "Enviar mensagens agora", None),
    UiStopCarrying => ("Stop carrying", "Parar de transportar", None),
    UiRemovePickupPoint => ("Remove pickup point", "Remover ponto de coleta", None),
    UiOrganUid => ("Organ UID", "UID do Organ", None),
    UiDelivery => ("Delivery", "Entrega", None),
    UiPrepareNextAction => ("Prepare next action", "Preparar próxima ação", None),
    UiPrepareConfigurationAction => ("Prepare configuration action", "Preparar ação de configuração", None),
    UiPrepareMapSources => ("Prepare map sources", "Preparar fontes do mapa", None),
    UiPrepareMapAction => ("Prepare map action", "Preparar ação do mapa", None),
    UiCancelPreparation => ("Cancel preparation", "Cancelar preparação", None),
    UiStopBehaviorWatch => ("Stop behavior watch", "Parar de observar comportamento", None),
    UiCreateMyOrgan => ("Create my Organ", "Criar meu Organ", None),
    UiRefreshDeviceStatusAndWaitingVisitors => ("Refresh device status and waiting visitors", "Atualizar dispositivos e visitantes em espera", None),
    UiIssueDeviceEnrolmentCode => ("Issue device enrolment code", "Gerar código de vinculação", None),
    UiJoinMyExistingOrgan => ("Join my existing Organ", "Entrar no meu Organ", None),
    UiAddAContactWithAPairingCodeOrRegisterAnA => ("Add a contact with a pairing code or register an address.", "Adicione um contato com um código ou registre um endereço.", None),
    EditMode => ("Edit mode", "Modo de edição", None),
    DoneEditing => ("Done editing", "Concluir edição", None),
    General => ("General", "Geral", None),
    SandStore => ("Sand store", "Loja de Sands", None),
    Customization => ("Customization", "Personalização", None),
    Workspaces => ("Workspaces", "Áreas de trabalho", None),
    Shortcuts => ("Shortcuts", "Atalhos", None),
    ShortcutUnfocus => ("Focus / Unfocus", "Focar / Desfocar", None),
    FocusTarget => ("Focus", "Focar", None),
    UnfocusTarget => ("Unfocus", "Desfocar", None),
    ShortcutDeleteSand => ("Delete selected Sands or Castles", "Excluir Sands ou Castles selecionados", None),
    ShortcutToggleEdit => ("Toggle edit mode", "Alternar modo de edição", None),
    ShortcutOverview => ("Overview", "Visão geral", None),
    ShortcutTiledView => ("Tiled view", "Visão em mosaico", None),
    OverviewMonitor => ("Monitor", "Monitor", None),
    OverviewItemList => ("Item list", "Lista de itens", None),
    OverviewCurrent => ("Current", "Atual", None),
    OverviewKeys => ("Arrow keys: choose · Enter: open · Escape: back", "Setas: escolher · Enter: abrir · Escape: voltar", None),
    ShortcutDesktopEdit => ("Toggle desktop edit mode", "Alternar edição da área de trabalho", None),
    ShortcutOpenOperation => ("Open Operation", "Abrir Operation", None),
    ShortcutForward => ("Move forward in 3D", "Avançar em 3D", None),
    ShortcutBackward => ("Move backward in 3D", "Recuar em 3D", None),
    ShortcutLeft => ("Move left in 3D", "Mover para a esquerda em 3D", None),
    ShortcutRight => ("Move right in 3D", "Mover para a direita em 3D", None),
    ShortcutDown => ("Move down in 3D", "Descer em 3D", None),
    ShortcutUp => ("Move up in 3D", "Subir em 3D", None),
    ShortcutTurnLeft => ("Turn left in 3D", "Virar à esquerda em 3D", None),
    ShortcutTurnRight => ("Turn right in 3D", "Virar à direita em 3D", None),
    ShortcutLookUp => ("Look up in 3D", "Olhar para cima em 3D", None),
    ShortcutLookDown => ("Look down in 3D", "Olhar para baixo em 3D", None),
    ShortcutFocusLeft => ("Focus the item on the left", "Focar o item à esquerda", None),
    ShortcutFocusDown => ("Focus the item below", "Focar o item abaixo", None),
    ShortcutFocusUp => ("Focus the item above", "Focar o item acima", None),
    ShortcutFocusRight => ("Focus the item on the right", "Focar o item à direita", None),
    ShortcutMoveLeft => ("Move the focused item left", "Mover o item focado à esquerda", None),
    ShortcutMoveDown => ("Move the focused item down", "Mover o item focado para baixo", None),
    ShortcutMoveUp => ("Move the focused item up", "Mover o item focado para cima", None),
    ShortcutMoveRight => ("Move the focused item right", "Mover o item focado à direita", None),
    ShortcutPointerMove => ("Move an item with the mouse", "Mover um item com o mouse", None),
    ShortcutPointerResize => ("Resize an item with the mouse", "Redimensionar um item com o mouse", None),
    ShortcutFloat => ("Toggle floating for the focused item", "Alternar flutuação do item focado", None),
    ShortcutTiling => ("Toggle workspace tiling", "Alternar organização da área de trabalho em mosaico", None),
    ShortcutCycleWidth => ("Cycle window width", "Alternar largura da janela", None),
    ShortcutShrinkWidth => ("Decrease item width", "Diminuir largura do item", None),
    ShortcutGrowWidth => ("Increase item width", "Aumentar largura do item", None),
    ShortcutShrinkHeight => ("Decrease item or row height", "Diminuir altura do item ou da linha", None),
    ShortcutGrowHeight => ("Increase item or row height", "Aumentar altura do item ou da linha", None),
    ShortcutCycleRowHeight => ("Cycle row height", "Alternar altura da linha", None),
    TilingOn => ("Tiling on", "Mosaico ativo", None),
    TilingOff => ("Tiling off", "Mosaico inativo", None),
    ShortcutFullscreen => ("Toggle fullscreen for the focused item", "Alternar tela cheia do item focado", None),
    ShortcutMaximize => ("Toggle maximize for the focused item", "Alternar maximização do item focado", None),
    ShortcutDesktopOperation => ("Open desktop Operation", "Abrir Operation na área de trabalho", None),
    ShortcutFocusLeftArrow => ("Focus left with an arrow key", "Focar à esquerda com a tecla de seta", None),
    ShortcutFocusDownArrow => ("Focus down with an arrow key", "Focar abaixo com a tecla de seta", None),
    ShortcutFocusUpArrow => ("Focus up with an arrow key", "Focar acima com a tecla de seta", None),
    ShortcutFocusRightArrow => ("Focus right with an arrow key", "Focar à direita com a tecla de seta", None),
    ShortcutClose => ("Close the focused item", "Fechar o item focado", None),
    ShortcutWorkspace1 => ("Select workspace 1", "Selecionar área de trabalho 1", None),
    ShortcutWorkspace2 => ("Select workspace 2", "Selecionar área de trabalho 2", None),
    ShortcutWorkspace3 => ("Select workspace 3", "Selecionar área de trabalho 3", None),
    ShortcutWorkspace4 => ("Select workspace 4", "Selecionar área de trabalho 4", None),
    ShortcutWorkspace5 => ("Select workspace 5", "Selecionar área de trabalho 5", None),
    ShortcutWorkspace6 => ("Select workspace 6", "Selecionar área de trabalho 6", None),
    ShortcutWorkspace7 => ("Select workspace 7", "Selecionar área de trabalho 7", None),
    ShortcutWorkspace8 => ("Select workspace 8", "Selecionar área de trabalho 8", None),
    ShortcutWorkspace9 => ("Select workspace 9", "Selecionar área de trabalho 9", None),
    ShortcutWorkspacePrevious => ("Previous workspace", "Área de trabalho anterior", None),
    ShortcutWorkspaceNext => ("Next workspace", "Próxima área de trabalho", None),
    ShortcutWorkspaceEarlier => ("Move workspace earlier", "Mover área de trabalho para antes", None),
    ShortcutWorkspaceLater => ("Move workspace later", "Mover área de trabalho para depois", None),
    ShortcutMoveWorkspace1 => ("Move item to workspace 1", "Mover item para a área de trabalho 1", None),
    ShortcutMoveWorkspace2 => ("Move item to workspace 2", "Mover item para a área de trabalho 2", None),
    ShortcutMoveWorkspace3 => ("Move item to workspace 3", "Mover item para a área de trabalho 3", None),
    ShortcutMoveWorkspace4 => ("Move item to workspace 4", "Mover item para a área de trabalho 4", None),
    ShortcutMoveWorkspace5 => ("Move item to workspace 5", "Mover item para a área de trabalho 5", None),
    ShortcutMoveWorkspace6 => ("Move item to workspace 6", "Mover item para a área de trabalho 6", None),
    ShortcutMoveWorkspace7 => ("Move item to workspace 7", "Mover item para a área de trabalho 7", None),
    ShortcutMoveWorkspace8 => ("Move item to workspace 8", "Mover item para a área de trabalho 8", None),
    ShortcutMoveWorkspace9 => ("Move item to workspace 9", "Mover item para a área de trabalho 9", None),
    ShortcutFocusMonitorLeft => ("Focus the monitor on the left", "Focar o monitor à esquerda", None),
    ShortcutFocusMonitorDown => ("Focus the monitor below", "Focar o monitor abaixo", None),
    ShortcutFocusMonitorUp => ("Focus the monitor above", "Focar o monitor acima", None),
    ShortcutFocusMonitorRight => ("Focus the monitor on the right", "Focar o monitor à direita", None),
    ShortcutMoveMonitorLeft => ("Move the focused item to the left monitor", "Mover o item focado para o monitor à esquerda", None),
    ShortcutMoveMonitorDown => ("Move the focused item to the monitor below", "Mover o item focado para o monitor abaixo", None),
    ShortcutMoveMonitorUp => ("Move the focused item to the monitor above", "Mover o item focado para o monitor acima", None),
    ShortcutMoveMonitorRight => ("Move the focused item to the right monitor", "Mover o item focado para o monitor à direita", None),
    ShortcutWorkspaceMonitorLeft => ("Move the workspace to the left monitor", "Mover a área de trabalho para o monitor à esquerda", None),
    ShortcutWorkspaceMonitorDown => ("Move the workspace to the monitor below", "Mover a área de trabalho para o monitor abaixo", None),
    ShortcutWorkspaceMonitorUp => ("Move the workspace to the monitor above", "Mover a área de trabalho para o monitor acima", None),
    ShortcutWorkspaceMonitorRight => ("Move the workspace to the right monitor", "Mover a área de trabalho para o monitor à direita", None),
    ShortcutRowMonitorLeft => ("Move row to the left monitor", "Mover linha para o monitor à esquerda", None),
    ShortcutRowMonitorDown => ("Move row to the monitor below", "Mover linha para o monitor abaixo", None),
    ShortcutRowMonitorUp => ("Move row to the monitor above", "Mover linha para o monitor acima", None),
    ShortcutRowMonitorRight => ("Move row to the right monitor", "Mover linha para o monitor à direita", None),
    ShortcutWindowRecord => ("Window properties", "Propriedades da janela", None),
    ShortcutStackLeft => ("Stack the focused item into the column on the left", "Agrupar o item focado na coluna à esquerda", None),
    ShortcutStackRight => ("Stack the focused item into the column on the right", "Agrupar o item focado na coluna à direita", None),
    ShortcutTerminal => ("Open the chosen terminal", "Abrir o terminal escolhido", None),
    ShortcutLauncher => ("Open the chosen application launcher", "Abrir o lançador de aplicativos escolhido", None),
    ExternalBrightnessDown => ("Decrease brightness", "Diminuir brilho", None),
    ExternalBrightnessUp => ("Increase brightness", "Aumentar brilho", None),
    ExternalVolumeDown => ("Decrease volume", "Diminuir volume", None),
    ExternalVolumeUp => ("Increase volume", "Aumentar volume", None),
    ExternalVolumeMute => ("Toggle audio mute", "Ativar ou desativar áudio", None),
    ExternalMicrophoneMute => ("Toggle microphone mute", "Ativar ou desativar microfone", None),
    ExternalMediaPlayPause => ("Play or pause media", "Reproduzir ou pausar mídia", None),
    ExternalMediaNext => ("Next media track", "Próxima faixa", None),
    ExternalMediaPrevious => ("Previous media track", "Faixa anterior", None),
    ExternalScreenshotScreen => ("Capture the screen", "Capturar a tela", None),
    ExternalScreenshotRegion => ("Capture a region", "Capturar uma região", None),
    ExternalEditor => ("Open the chosen editor", "Abrir o editor escolhido", None),
    ExternalDisplayOff => ("Turn displays off", "Desligar telas", None),
    ExternalDisplayOn => ("Turn displays on", "Ligar telas", None),
    ShortcutLock => ("Request the chosen screen locker", "Solicitar o bloqueador de tela escolhido", None),
    ShortcutLogout => ("Log out of Park", "Sair do Park", None),
    ShortcutRecentNext => ("Next recent window", "Próxima janela recente", None),
    ShortcutRecentPrevious => ("Previous recent window", "Janela recente anterior", None),
    RecentWindows => ("Recent windows", "Janelas recentes", None),
    RecentHelp => ("Release the shared hold modifier to switch. Escape cancels; a click selects.", "Solte o modificador compartilhado para alternar. Escape cancela; um clique seleciona.", None),
    ParkLogoutTitle => ("Log out of Park?", "Sair do Park?", None),
    ParkLogoutDescription => ("Save Lince changes and end this Park session.", "Salvar as alterações do Lince e encerrar esta sessão do Park.", None),
    ParkLogoutBusy => ("Park could not accept logout. Your session remains open; try again.", "O Park não pôde aceitar a saída. Sua sessão continua aberta; tente novamente.", None),
    ParkSettingsDescription => ("Configure monitors, layout and the shared commands for Park and the canvas.", "Configure monitores, disposição e os comandos compartilhados entre Park e a tela.", None),
    ParkMonitors => ("Monitors", "Monitores", None),
    ParkArrangeMonitors => ("Arrange monitors", "Organizar monitores", None),
    ParkMonitorHost => ("Physical monitors belong to the host compositor in Sandbox.", "No Sandbox, os monitores físicos são controlados pelo compositor do sistema.", None),
    ParkMonitorDrag => ("Drag a monitor or edit its coordinates. Apply tests the layout before a 15-second confirmation.", "Arraste um monitor ou edite suas coordenadas. Aplicar testa a disposição antes da confirmação de 15 segundos.", None),
    ParkMonitorIdentify => ("Identify", "Identificar", None),
    ParkMonitorScale => ("Scale", "Escala", None),
    ParkMonitorModes => ("Resolution and refresh rate", "Resolução e taxa de atualização", None),
    ParkMonitorTest => ("Test", "Testar", None),
    ParkMonitorKeep => ("Keep changes", "Manter alterações", None),
    ParkMonitorRevert => ("Revert", "Reverter", None),
    ParkMonitorReference => ("Reference", "Referência", None),
    ParkMonitorLeft => ("Left of", "À esquerda de", None),
    ParkMonitorRight => ("Right of", "À direita de", None),
    ParkMonitorAbove => ("Above", "Acima de", None),
    ParkMonitorBelow => ("Below", "Abaixo de", None),
    ParkMonitorStale => ("Monitor configuration changed. Reload this draft before applying it.", "A configuração dos monitores mudou. Atualize este rascunho antes de aplicá-lo.", None),
    AreasInfluence => ("Areas of influence", "Áreas de influência", None),
    CloseEditMode => ("Close edit mode", "Fechar modo de edição", None),
    AlwaysControlsOn => ("Always show controls: On", "Sempre mostrar controles: ativado", None),
    AlwaysControlsOff => ("Always show controls: Off", "Sempre mostrar controles: desativado", None),
    EditComponent => ("Edit native component", "Editar componente nativo", None),
    SurfaceEffect => ("Sand surface effect…", "Efeito de superfície do Sand…", None),
    NewWorkspace => ("New workspace", "Nova área de trabalho", None),
    LessRetention => ("Keep 1 day less", "Manter por um dia a menos", None),
    MoreRetention => ("Keep 1 day more", "Manter por um dia a mais", None),
    TrashWorkspace => ("Move workspace to Trash", "Mover área de trabalho para a lixeira", None),
    KeepWorkspace => ("Keep workspace", "Manter área de trabalho", None),
    Filter => ("Filter", "Filtrar", None),
    FilterSandStore => ("Filter Sand store", "Filtrar loja de Sands", None),
    InWorkspace => ("In this workspace", "Nesta área de trabalho", None),
    CloseNotifications => ("Close notifications", "Fechar notificações", None),
    NoNotificationsShort => ("No notifications.", "Nenhuma notificação.", None),
    DeleteNotifications => ("Delete all notifications", "Excluir todas as notificações", None),
    CloseToast => ("Close notification toast", "Fechar aviso de notificação", None),
    DeleteNotification => ("Delete notification", "Excluir notificação", None),
    NewFile => ("New file", "Novo arquivo", None),
    Choose => ("Choose…", "Escolher…", None),
    Up => ("Up", "Subir", None),
    NewFolder => ("New folder", "Nova pasta", None),
    DeletePrompt => ("Delete…", "Excluir…", None),
    UndoDelete => ("Undo delete", "Desfazer exclusão", None),
    FindPath => ("Find a path in the selected roots", "Encontrar um caminho nas raízes selecionadas", None),
    Tree => ("Tree", "Árvore", None),
    Grid => ("Grid", "Grade", None),
    Ignored => ("Ignored", "Ignorados", None),
    Extract => ("Extract", "Extrair", None),
    OpenPrompt => ("Open…", "Abrir…", None),
    SaveAs => ("Save as…", "Salvar como…", None),
    Redo => ("Redo", "Refazer", None),
    CloseTab => ("Close tab", "Fechar aba", None),
    Discard => ("Discard…", "Descartar…", None),
    RecoverDrafts => ("Recover drafts", "Recuperar rascunhos", None),
    Find => ("Find", "Localizar", None),
    LanguageTools => ("Language tools", "Ferramentas de linguagem", None),
    Format => ("Format", "Formatar", None),
    CompleteCode => ("Complete code", "Completar código", None),
    EncryptedBackup => ("Encrypted owner backup", "Backup criptografado do proprietário", None),
    NewBackupFile => ("New backup file", "Novo arquivo de backup", None),
    BackupPassphrase => ("Backup passphrase", "Frase secreta do backup", None),
    RepeatBackupPassphrase => ("Repeat backup passphrase", "Repita a frase secreta do backup", None),
    BackupReopen => ("Back up and reopen Lince", "Fazer backup e reabrir o Lince", None),
    PassphraseHelp => ("Use a long passphrase and keep it with your backup; it is required to open the file.", "Use uma frase secreta longa e guarde-a com o backup; ela é necessária para abrir o arquivo.", None),
    LocalOwner => ("Local Organ · owner connection", "Organ local · conexão do proprietário", None),
    LoadingUsers => ("Loading users and Roles…", "Carregando usuários e Roles…", None),
    NewPassword => ("New password · leave blank to keep it", "Nova senha · deixe em branco para manter a atual", None),
    SaveUser => ("Save user details", "Salvar dados do usuário", None),
    DeleteRole => ("Delete Role", "Excluir Role", None),
    DeleteUser => ("Soft-delete user", "Excluir usuário sem apagar o histórico", None),
    VocabularyLanguageHelp => ("Vocabulary wording can change independently. Choose the interface language in Configuration.", "Os termos do vocabulário podem mudar de forma independente. Escolha o idioma da interface em Configuração.", None),
    Save => ("Save", "Salvar", None),
    Cancel => ("Cancel", "Cancelar", None),
    Close => ("Close", "Fechar", None),
    Open => ("Open", "Abrir", None),
    Delete => ("Delete", "Excluir", None),
    Remove => ("Remove", "Remover", None),
    Add => ("Add", "Adicionar", None),
    Edit => ("Edit", "Editar", None),
    Refresh => ("Refresh", "Atualizar", None),
    Previous => ("Previous", "Anterior", None),
    Next => ("Next", "Próximo", None),
    Back => ("Back", "Voltar", None),
    Search => ("Search", "Buscar", None),
    Clear => ("Clear", "Limpar", None),
    Reset => ("Reset", "Redefinir", None),
    Apply => ("Apply", "Aplicar", None),
    Undo => ("Undo", "Desfazer", None),
    Name => ("Name", "Nome", Some("adnila")),
    Title => ("Title", "Título", Some("ardnila")),
    Description => ("Description", "Descrição", Some("afçäla")),
    Message => ("Message", "Mensagem", Some("amäla")),
    Information => ("Information", "Informações", Some("aţčäla")),
    Settings => ("Settings", "Configurações", None),
    Configuration => ("Configuration", "Configuração", None),
    Language => ("Language", "Idioma", None),
    InterfaceLanguage => ("Interface language", "Idioma da interface", None),
    LanguageSaved => ("Language saved.", "Idioma salvo.", None),
    IthkuilFallback => ("New Ithkuil is experimental. Missing translations use English.", "O novo Ithkuil é experimental. Traduções ausentes usam inglês.", None),
    ActiveLanguage => ("Current interface language", "Idioma atual da interface", None),
    Loading => ("Loading…", "Carregando…", None),
    Saving => ("Saving…", "Salvando…", None),
    Saved => ("Saved.", "Salvo.", None),
    LoadingConfiguration => ("Loading configuration…", "Carregando configuração…", None),
    WaitForRequest => ("Wait for the current request to finish", "Aguarde a conclusão da solicitação atual", None),
    SavedRefresh => ("Saved. Refresh to read the current settings.", "Salvo. Atualize para ler as configurações atuais.", None),
    LoadedSettings => ("Loaded. Changes are saved when submitted.", "Carregado. As alterações são salvas ao serem enviadas.", None),
    LaboratoryUnavailable => ("Changes are unavailable in the Laboratory", "As alterações estão indisponíveis no Laboratório", None),
    ConfigurationUnavailable => ("Configuration is unavailable in the Laboratory", "A configuração está indisponível no Laboratório", None),
    CellUnavailable => ("The Cell is unavailable", "A Cell está indisponível", None),
    RuntimeUnavailable => ("The local runtime is unavailable", "O ambiente local de execução está indisponível", None),
    ConfigurationClosed => ("Configuration is closed", "A configuração está fechada", None),
    LoadConfigurationFirst => ("Load the configuration first", "Carregue a configuração primeiro", None),
    Cell => ("Cell", "Cell", None),
    Discovery => ("Discovery", "Descoberta", None),
    Storage => ("Storage", "Armazenamento", None),
    Contacts => ("Contacts", "Contatos", None),
    LocalIdentity => ("How this Organ identifies itself locally", "Como este Organ se identifica localmente", None),
    DescriptiveAddress => ("Descriptive address", "Endereço descritivo", None),
    SaveIdentity => ("Save identity", "Salvar identidade", None),
    DiscoveryHelp => ("Where this Cell can be found. These settings do not create trust.", "Onde esta Cell pode ser encontrada. Estas configurações não estabelecem confiança.", None),
    FindLan => ("Find devices on this Wi-Fi", "Encontrar dispositivos neste Wi-Fi", None),
    LanDuration => ("Visible for 15 minutes. Uses LAN only.", "Visível por 15 minutos. Usa apenas a rede local.", None),
    AdvertiseLan => ("Find and advertise Cells on this LAN", "Encontrar e anunciar Cells nesta rede local", None),
    InternetReachability => ("Internet reachability", "Acesso pela internet", None),
    DirectConnections => ("Allow direct internet connections (reveals this machine’s address)", "Permitir conexões diretas pela internet (revela o endereço desta máquina)", None),
    UnknownConversations => ("Accept unknown conversations", "Aceitar conversas desconhecidas", None),
    LanMinutes => ("LAN presence in minutes (0 means no time limit)", "Presença na rede local em minutos (0 significa sem limite)", None),
    RelayUrls => ("HTTPS connection relay URLs, separated by commas (blank uses Iroh preset)", "URLs HTTPS de retransmissão, separadas por vírgulas (em branco usa o padrão do Iroh)", None),
    SaveDiscovery => ("Save discovery and restart connections", "Salvar descoberta e reiniciar conexões", None),
    DiscoveryRestartHelp => ("Changing reach or relay selection restarts live connections. Connection relays help devices communicate while online; selected Lince mailboxes retain encrypted messages while a person is offline. Local-only reach uses no connection relay.", "Alterar o alcance ou os retransmissores reinicia as conexões ativas. Retransmissores conectam dispositivos online; caixas postais do Lince guardam mensagens criptografadas enquanto a pessoa está offline. O alcance apenas local não usa retransmissores.", None),
    PeerPort => ("Peer UDP port (0 chooses automatically)", "Porta UDP dos pares (0 escolhe automaticamente)", None),
    SavePeerPort => ("Save peer port", "Salvar porta dos pares", None),
    LoadingPeers => ("Loading peer addresses…", "Carregando endereços dos pares…", None),
    DiskBudget => ("Disk budget in MiB (0 means unlimited)", "Limite de disco em MiB (0 significa ilimitado)", None),
    SaveDiskBudget => ("Save disk budget", "Salvar limite de disco", None),
    LoadingDisk => ("Loading disk usage…", "Carregando uso do disco…", None),
    SavingDisk => ("Saving disk budget…", "Salvando limite de disco…", None),
    SelectContactHelp => ("Select a contact above to edit its properties", "Selecione um contato acima para editar suas propriedades", None),
    NoContactSelected => ("Trust: no contact selected", "Confiança: nenhum contato selecionado", None),
    Trust => ("Trust", "Confiança", None),
    Proximity => ("Proximity (non-negative whole number)", "Proximidade (número inteiro não negativo)", None),
    SaveContact => ("Save contact", "Salvar contato", None),
    NoContacts => ("No contacts yet", "Ainda não há contatos", None),
    On => ("on", "ativado", None),
    Off => ("off", "desativado", None),
    Unlimited => ("unlimited", "ilimitado", None),
    Unknown => ("unknown", "desconhecido", None),
    Known => ("known", "conhecido", None),
    Blocked => ("blocked", "bloqueado", None),
    Licenses => ("Licenses and credits", "Licenças e créditos", None),
    Square => ("Square", "Quadrado", None),
    PlainText => ("Plain text", "Texto simples", Some("aňala")),
    EditableText => ("Editable text", "Texto editável", None),
    Operation => ("Operation", "Operação", None),
    TimeCastle => ("Time Castle", "Castelo do tempo", None),
    AccessControl => ("Access Control", "Controle de acesso", None),
    Visibility => ("Visibility", "Visibilidade", None),
    HandCamera => ("Hand Camera Castle", "Castelo de câmera da mão", None),
    Video => ("Video Castle", "Castelo de vídeo", None),
    Sync => ("Sync", "Sincronização", None),
    Terminal => ("Terminal", "Terminal", None),
    Organ => ("Organ", "Organ", None),
    Todo => ("Todo", "Tarefas", None),
    Ontology => ("Ontology", "Ontologia", None),
    EmptySpaceHelp => ("An empty space to compose with.", "Um espaço vazio para compor.", None),
    PlainTextHelp => ("A simple text label.", "Um rótulo de texto simples.", None),
    EditableTextHelp => ("A note you can write in.", "Uma nota em que você pode escrever.", None),
    OperationHelp => ("Run commands or set a Record quantity to zero by slug.", "Execute comandos ou zere a quantidade de um Record pelo slug.", None),
    TimeCastleHelp => ("A quiet clock for upcoming work. Unfold the timeline or open its scheduling and stopwatch controls.", "Um relógio discreto para o trabalho futuro. Expanda a linha do tempo ou abra os controles de agendamento e cronômetro.", None),
    AccessControlHelp => ("Manage local users, Roles and permissions.", "Gerencie usuários locais, Roles e permissões.", None),
    VisibilityHelp => ("Compose Organ and proximity rules for Record data, saved places, and live locations.", "Componha regras de Organ e proximidade para dados de Records, lugares salvos e localizações ao vivo.", None),
    TrustHelp => ("Review signed contact disclosures and permitted paths for transfer evidence analysis.", "Revise divulgações assinadas de contatos e caminhos permitidos para analisar evidências de transferências.", None),
    HandCameraHelp => ("Move the 2D camera with an open hand using your webcam.", "Mova a câmera 2D com a mão aberta usando a webcam.", None),
    VideoHelp => ("Watch live memory-only Signals and play GIF videos.", "Assista a Signals ao vivo mantidos apenas na memória e reproduza vídeos GIF.", None),
    SyncHelp => ("Sync a Protein to a directory as .lingua or Markdown.", "Sincronize um Protein com uma pasta como .lingua ou Markdown.", None),
    TerminalHelp => ("A local shell powered by libghostty.", "Um shell local com libghostty.", None),
    ConfigurationHelp => ("Cell identity, discovery, storage, and contacts.", "Identidade da Cell, descoberta, armazenamento e contatos.", None),
    OrganHelp => ("Pairing, contacts, nearby chat, discovery, devices, sharing and mail.", "Pareamento, contatos, conversa por proximidade, descoberta, dispositivos, compartilhamento e mensagens.", None),
    OntologyHelp => ("Manage Linguas, concepts, hierarchy and Record assertions.", "Gerencie Linguas, conceitos, hierarquia e afirmações de Records.", None),
    TodoHelp => ("A live task queue with completion, undo, and saved Proteins.", "Uma fila de tarefas ao vivo com conclusão, desfazer e Proteins salvos.", None),
    Recenter => ("Recenter", "Centralizar", None),
    BringHere => ("Bring Sands here", "Trazer Sands para cá", None),
    ZoomOut => ("Zoom out", "Diminuir zoom", None),
    ResetZoom => ("Reset zoom to 100%", "Redefinir zoom para 100%", None),
    ZoomIn => ("Zoom in", "Aumentar zoom", None),
    Notifications => ("Notifications", "Notificações", None),
    NoNotifications => ("No notifications yet.", "Ainda não há notificações.", None),
    DeleteAll => ("Delete all", "Excluir tudo", None),
    Dismiss => ("Dismiss", "Dispensar", None),
    DismissAll => ("Dismiss all", "Dispensar tudo", None),
    Details => ("Details", "Detalhes", None),
    Source => ("Source", "Origem", None),
    Version => ("Version", "Versão", None),
    Commit => ("Commit", "Commit", None),
    Directory => ("Directory", "Pasta", None),
    FioteChatOnly => ("Chat only", "Só conversa", None),
    FioteChatOnlyFor => ("Chat only for", "Só conversa para", None),
    FioteChatOnlyHelp => (
        "Answer from the conversation without using tools in this thread",
        "Responder com base na conversa, sem usar ferramentas neste tópico",
        None
    ),
    FioteShowCanvas => ("Show on canvas", "Mostrar na tela", None),
    FioteShowCanvasHelp => (
        "Bring the sketch and this conversation into view.",
        "Mostrar o esboço junto com esta conversa.",
        None
    ),
    CheckUpdates => ("Check for updates", "Verificar atualizações", None),
    DownloadRestart => ("Download and restart", "Baixar e reiniciar", None),
    Restart => ("Restart", "Reiniciar", None),
    Laboratory => ("Laboratory", "Laboratório", None),
    OpenInformation => ("Open Information", "Abrir informações", None),
    Vocabularies => ("Vocabularies", "Vocabulários", None),
    ConceptHierarchy => ("Concepts and hierarchy", "Conceitos e hierarquia", None),
    RecordAssertions => ("Record assertions", "Afirmações de Records", None),
    TermsTranslations => ("Terms and translations", "Termos e traduções", None),
    RecordHistory => ("Record history", "Histórico de Records", None),
    KnowledgeSources => ("Knowledge sources", "Fontes de conhecimento", None),
    LoadingOntology => ("Loading ontology…", "Carregando ontologia…", None),
    TermName => ("Term or original name", "Termo ou nome original", None),
    LanguageTag => ("Language tag (en, pt-BR, art-x-ithkuil; empty for all languages)", "Código de idioma (en, pt-BR, art-x-ithkuil; vazio para todos)", None),
    DefinitionNew => ("Definition (new Concept or new version)", "Definição (novo Concept ou nova versão)", None),
    CreateMeaning => ("Create a different meaning", "Criar um significado diferente", None),
    ReviseDefinition => ("Save new definition version", "Salvar nova versão da definição", None),
    InspectMeaning => ("Inspect meaning and its uses", "Inspecionar significado e seus usos", None),
    AddAlternative => ("Add alternative", "Adicionar alternativa", None),
    EditTerm => ("Edit selected term", "Editar termo selecionado", None),
    RemoveTerm => ("Remove selected term", "Remover termo selecionado", None),
    PreferredTerm => ("Toggle preferred term", "Alternar termo preferido", None),
    PersonalTerm => ("Toggle personal term", "Alternar termo pessoal", None),
    UseDisplayLanguage => ("Use this vocabulary language", "Usar este idioma do vocabulário", None),
    UseContextWording => ("Use selected wording in this context", "Usar a expressão selecionada neste contexto", None),
    UseEnteredWording => ("Use my entered wording in this context", "Usar minha expressão digitada neste contexto", None),
    HideSourceTerm => ("Hide selected source term", "Ocultar termo de origem selecionado", None),
    ShowSourceTerm => ("Show selected source term", "Mostrar termo de origem selecionado", None),
    OriginalWording => ("Restore original wording", "Restaurar expressão original", None),
    AutomaticWording => ("Use automatic wording", "Usar expressão automática", None),
    FeatureMeanings => ("Feature meanings", "Significados de funcionalidades", None),
    ExportTranslations => ("Export shared translations", "Exportar traduções compartilhadas", None),
    InspectTranslations => ("Inspect translation package", "Inspecionar pacote de traduções", None),
    ImportTranslations => ("Add reviewed translations", "Adicionar traduções revisadas", None),
    TaskDone => ("Done", "Concluir", None),
    SavingTask => ("Saving task…", "Salvando tarefa…", None),
    TaskSaved => ("Saved", "Salva", None),
    EnterTask => ("Enter a task of 1–4096 characters", "Digite uma tarefa de 1 a 4096 caracteres", None),
    QueueLoading => ("Loading tasks…", "Carregando tarefas…", None),
    QueueWait => ("Wait for the task queue to load", "Aguarde o carregamento da fila de tarefas", None),
    QueueInvalid => ("Task quantity is invalid", "A quantidade da tarefa é inválida", None),
    QueueSelect => ("Select a task first", "Selecione uma tarefa primeiro", None),
    QueueMissing => ("The task is no longer in this queue", "A tarefa não está mais nesta fila", None),
    QueueCompleted => ("This task is already complete", "Esta tarefa já foi concluída", None),
    QueueEmpty => ("There is no completion to undo", "Não há nenhuma conclusão para desfazer", None),
    QueueProtein => ("Protein reference is too long", "A referência do Protein é longa demais", None),
    EmptyTaskQueue => ("Nothing needs doing.", "Nenhuma tarefa pendente.", None),
    TaskQueueWait => ("Waiting for tasks…", "Aguardando tarefas…", None),
    TaskQueueLive => ("Live · j/k or arrows select; Enter or Space completes", "Ao vivo · j/k ou setas selecionam · Enter ou Espaço conclui", None),
    TodoFocus => ("Todo focus", "Foco nas tarefas", None),
    SavedProteinQuery => ("Saved Protein name, slug or uid (blank uses the focus queue)", "Nome, slug ou uid de um Protein salvo (em branco usa a fila de foco)", None),
    UseProtein => ("Use Protein", "Usar Protein", None),
    ShowIdsOff => ("Show ids: off", "Mostrar identificadores: desativado", None),
    ShowIdsOn => ("Show ids: on", "Mostrar identificadores: ativado", None),
    UndoCompletion => ("Undo completion", "Desfazer conclusão", None),
    ConnectingQueue => ("Connecting to the focus queue…", "Conectando à fila de foco…", None),
    NewTask => ("New task", "Nova tarefa", None),
    AddTask => ("Add task", "Adicionar tarefa", None),
    Complete => ("Complete", "Concluir", None),
    NoTasks => ("No tasks", "Nenhuma tarefa", None),
    Focus => ("Focus", "Foco", None),
    Workspace => ("Workspace", "Área de trabalho", None),
    Appearance => ("Appearance", "Aparência", None),
    KeyboardShortcuts => ("Shortcuts", "Atalhos", None),
    RestoreDefaults => ("Restore defaults", "Restaurar padrões", None),
    Enabled => ("Enabled", "Ativado", None),
    Disabled => ("Disabled", "Desativado", None),
    Confirm => ("Confirm", "Confirmar", None),
    Password => ("Password", "Senha", None),
    Username => ("Username", "Nome de usuário", None),
    SignIn => ("Sign in", "Entrar", None),
    SignOut => ("Sign out", "Sair", None),
    CreateUser => ("Create user", "Criar usuário", None),
    Users => ("Users", "Usuários", None),
    Roles => ("Roles", "Roles", None),
    Permissions => ("Permissions", "Permissões", None),
    OwnerBackup => ("Owner backup", "Backup do proprietário", None),
    Passphrase => ("Passphrase", "Frase secreta", None),
    ChooseFile => ("Choose file", "Escolher arquivo", None),
    CreateBackup => ("Create backup", "Criar backup", None),
    RestoreBackup => ("Restore backup", "Restaurar backup", None),
    Export => ("Export", "Exportar", None),
    Import => ("Import", "Importar", None),
    Copy => ("Copy", "Copiar", None),
    Paste => ("Paste", "Colar", None),
    Cut => ("Cut", "Recortar", None),
    SelectAll => ("Select all", "Selecionar tudo", None),
    Rename => ("Rename", "Renomear", None),
    Duplicate => ("Duplicate", "Duplicar", None),
    Move => ("Move", "Mover", None),
    Connect => ("Connect", "Conectar", None),
    Disconnect => ("Disconnect", "Desconectar", None),
    Retry => ("Retry", "Tentar novamente", None),
    Ready => ("Ready", "Pronto", None),
    Start => ("Start", "Iniciar", None),
    Stop => ("Stop", "Parar", None),
    Pause => ("Pause", "Pausar", None),
    Resume => ("Resume", "Retomar", None),
    StoreTab => ("Store", "Loja", None),
    AreasTab => ("Areas", "Áreas", None),
    SaveBeforeQuit => ("Save changes to open files before quitting?", "Salvar as alterações nos arquivos abertos antes de sair?", None),
    DiscardChanges => ("Discard", "Descartar", None),
    UnsavedFiles => ("Unsaved files", "Arquivos não salvos", None),
    KeepOffline => ("Keep offline", "Manter offline", None),
    AvailableOffline => ("Available offline", "Disponível offline", None),
    OpenDocumentFirst => ("Open a document first.", "Abra um documento primeiro.", None),
    KeepingDocument => ("Keeping document…", "Salvando documento…", None),
    DocumentKeepFailed => ("Could not keep this document offline.", "Não foi possível manter este documento offline.", None),
    ChooseImage => ("Choose an image", "Escolher uma imagem", None),
    ImageOpenFailed => ("Could not open the picture.", "Não foi possível abrir a imagem.", None),
    ImageStatus => ("Image Sand status", "Estado do Sand de imagem", None),
    ScheduleSource => ("Schedule source", "Origem da agenda", None),
    ScheduleOrgan => ("Cell Organ UID (empty for local)", "UID do Organ da Cell (em branco para usar a local)", None),
    NextVoice => ("Next voice", "Próxima voz", None),
    TestSound => ("Test sound", "Testar som", None),
    SoundStatus => ("sound status", "Estado do som", None),
}

pub const ITHKUIL_LEXICON: &str = "https://ithkuil.net/New_Ithkuil_Lexicon.pdf";
pub const ITHKUIL_LEXICON_VERSION: &str = "1.0.1.1";
pub const TNIL_LICENSE: &str = include_str!("../licenses/tnil-MIT.txt");

static ACTIVE: OnceLock<&'static Catalog> = OnceLock::new();
static NATIVE: OnceLock<Result<Vec<Arc<lince_ithkuil::Script>>, &'static str>> = OnceLock::new();

#[inline]
pub fn catalog() -> &'static Catalog {
    ACTIVE.get().copied().unwrap_or(&ENGLISH)
}

fn select(selection: &OnceLock<&'static Catalog>, language: Language) -> Result<(), &'static str> {
    let active = selection.get_or_init(|| language.catalog());
    if active.language == language {
        Ok(())
    } else {
        Err("The startup language has already been selected")
    }
}

pub fn initialize(language: Language) -> Result<(), &'static str> {
    if ACTIVE.get().is_some() {
        return select(&ACTIVE, language);
    }
    if language == Language::Ithkuil {
        NATIVE
            .get_or_init(|| {
                Token::ALL
                    .iter()
                    .filter_map(|token| {
                        let text = ITHKUIL.get(*token);
                        (text != ENGLISH.get(*token)).then_some(text)
                    })
                    .map(|text| {
                        lince_ithkuil::render(text)
                            .map(Arc::new)
                            .map_err(|_| "A built-in Ithkuil translation cannot be rendered")
                    })
                    .collect()
            })
            .as_ref()
            .map_err(|error| *error)?;
    }
    select(&ACTIVE, language)
}

pub fn native_text(value: &str) -> Option<&'static Arc<lince_ithkuil::Script>> {
    if catalog().language != Language::Ithkuil {
        return None;
    }
    NATIVE
        .get()?
        .as_ref()
        .ok()?
        .iter()
        .find(|script| script.romanization() == value)
}

#[cfg(test)]
mod tests {
    use tnil::gloss::{Gloss, GlossFlags};

    use super::*;

    #[test]
    fn every_token_has_english_and_brazilian_portuguese() {
        for token in Token::ALL {
            assert!(!ENGLISH.get(*token).is_empty(), "{token:?}");
            assert!(!PORTUGUESE.get(*token).is_empty(), "{token:?}");
            assert!(!ITHKUIL.get(*token).is_empty(), "{token:?}");
        }
        assert_eq!(PORTUGUESE.get(Token::Save), "Salvar");
        assert_eq!(PORTUGUESE.get(Token::Close), "Fechar");
    }

    #[test]
    fn ithkuil_falls_back_to_the_same_static_english_text() {
        assert!(std::ptr::eq(
            ITHKUIL.get(Token::LanguageSaved),
            ENGLISH.get(Token::LanguageSaved),
        ));
        assert_ne!(ITHKUIL.get(Token::Name), ENGLISH.get(Token::Name));
    }

    #[test]
    fn ithkuil_terms_parse_with_the_expected_roots_and_specifications() {
        for (token, gloss) in [
            (Token::Name, "S1-dn-OBJ"),
            (Token::Title, "S1-rdn-OBJ"),
            (Token::Description, "S1-fç-CTE"),
            (Token::Message, "S1-m-CTE"),
            (Token::Information, "S1-ţč-CTE"),
            (Token::PlainText, "S1-ň"),
        ] {
            let word: tnil::prelude::Word = ITHKUIL.get(token).parse().unwrap();
            assert_eq!(word.gloss(GlossFlags::NONE), gloss, "{token:?}");
            let reparsed: tnil::prelude::Word = word.to_string().parse().unwrap();
            assert_eq!(word, reparsed);
        }
    }

    #[test]
    fn selection_is_immutable_and_lookups_reuse_static_storage() {
        let selection = OnceLock::new();
        select(&selection, Language::PortugueseBrazil).unwrap();
        let active = *selection.get().unwrap();
        let first = active.get(Token::Save);
        for _ in 0..100_000 {
            assert!(std::ptr::eq(first, active.get(Token::Save)));
        }
        select(&selection, Language::PortugueseBrazil).unwrap();
        assert!(select(&selection, Language::Ithkuil).is_err());
        assert_eq!(
            selection.get().unwrap().language,
            Language::PortugueseBrazil
        );
    }

    #[test]
    fn language_tags_are_explicit_and_case_insensitive() {
        for language in Language::ALL {
            assert_eq!(Language::from_tag(language.tag()), Some(language));
        }
        assert_eq!(
            Language::from_tag("PT-br"),
            Some(Language::PortugueseBrazil)
        );
        assert_eq!(Language::from_tag("art-x-ITHKUIL"), Some(Language::Ithkuil));
        assert_eq!(Language::from_tag("en"), Some(Language::English));
        assert_eq!(Language::from_tag("unsupported"), None);
    }
}
