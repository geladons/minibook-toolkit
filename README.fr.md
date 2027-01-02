# MiniBook Toolkit

[English](README.md) · [Русский](README.ru.md) · [Deutsch](README.de.md) · [Español](README.es.md) · **Français** · [Português](README.pt-BR.md) · [中文](README.zh.md) · [日本語](README.ja.md)

[![Latest release](https://img.shields.io/github/v/release/geladons/minibook-toolkit?logo=github&label=release&color=2878d0)](https://github.com/geladons/minibook-toolkit/releases/latest)
[![Total release downloads](https://img.shields.io/github/downloads/geladons/minibook-toolkit/total?label=downloads&color=13865c&cacheSeconds=300)](https://github.com/geladons/minibook-toolkit/releases)
[![GitHub stars](https://img.shields.io/github/stars/geladons/minibook-toolkit?logo=github&label=stars&color=e5aa24&cacheSeconds=300)](https://github.com/geladons/minibook-toolkit/stargazers)

[![Licence : MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Plateforme : Windows · Linux](https://img.shields.io/badge/platform-Windows%20%C2%B7%20Linux-lightgrey.svg)](#état)
[![Rust : édition 2021](https://img.shields.io/badge/rust-edition%202021-orange.svg)](#pile-technique)

**Le centre de contrôle que le CHUWI MiniBook X n'a jamais reçu en usine — modes d'alimentation, analyse forensique de la décharge en veille, télémétrie du ventilateur et de la batterie, entretien de l'écran — dans une minuscule application de zone de notification, sans pilote. Elle fonctionne aussi sur n'importe quel PC Windows comme commutateur rapide de modes d'alimentation Eco / Normal / Max.**

<p><img src="docs/screenshots/panel.png" height="540" alt="Panneau déroulant : cartes de modes, contrôles système rapides, télémétrie en direct de la batterie, du CPU et du ventilateur"></p>

## État

Implémentation clean-room, `0.19.0`, sous licence MIT, sans code ni ressources provenant de produits tiers. Windows est la principale plateforme testée — développement et validation ont été réalisés sur un vrai CHUWI MiniBook X (Intel U300) utilisé quotidiennement, et chaque mesure observable depuis l'extérieur est consignée dans [`AGENT_LOG.md`](AGENT_LOG.md). Le backend Linux est implémenté contre `power-profiles-daemon` et vérifié à la compilation, mais n'a pas encore été exécuté sur du matériel Linux physique. **527 tests automatisés réussis.** L'installeur 0.19.0 a été testé sur une copie de l'application en cours d'exécution.

## Captures d'écran

Le panneau déroulant s'ancre au bord de la zone de notification grâce à l'API documentée `Shell_NotifyIconGetRect` — cliquez avec le bouton droit sur l'icône. Le clic gauche ouvre le centre de contrôle ; Maj+clic droit ouvre le menu classique de secours. La télémétrie en direct (watts de la batterie, CPU, régime du ventilateur) n'est mise à jour que pendant que le panneau est visible ; sur les écrans courts et larges, le panneau se réorganise en deux colonnes selon l'échelle de texte Windows actuelle :

<table>
<tr>
<td><img src="docs/screenshots/widget.png" alt="Widget flottant"></td>
<td><img src="docs/screenshots/settings-overview.png" alt="Vue d'ensemble des paramètres avec l'état en direct de la machine" width="510"></td>
</tr>
<tr>
<td align="center"><em>Le widget flottant sans bordure : trois boutons de mode, ligne compacte de données en direct, pastilles Agent / Écran / Extinction de l'écran.</em></td>
<td align="center"><em>Paramètres → Vue d'ensemble : état en direct de la machine, démarrage automatique, langue — une seule fenêtre pour tout, sans modification de TOML.</em></td>
</tr>
</table>

![assistant de premier démarrage](docs/screenshots/onboarding.png)

*Les installations réellement nouvelles bénéficient d'un assistant de premier démarrage à usage unique : une analyse honnête et en lecture seule de la machine, sans activation cachée, et que l'on peut ignorer à tout moment. Il ne réapparaît jamais une fois terminé — et ne s'affiche jamais sur les installations mises à niveau.*

## Fonctionnalités

**Contrôle de l'alimentation — sans pilote, sans service, sans droits administrateur**

- **Trois modes d'alimentation — Eco / Normal / Max** — en un clic depuis le panneau déroulant de la zone de notification, le widget flottant, les raccourcis clavier ou le menu classique. Le plan d'alimentation hérité *et* la couche "mode d'alimentation" de Windows 11 changent ensemble ; les appels sensibles à la latence s'exécutent dans le processus, hors du thread d'interface.
- **État effectif honnête.** Un changement externe de plan d'alimentation (par Windows lui-même ou par un autre outil) est détecté en environ 2 secondes grâce à la notification de registre documentée — chaque surface affiche ce que la machine exécute réellement, pas le dernier clic.
- **Mode Agent** — la mise en veille par inactivité et celle à la fermeture du capot sont désactivées, tandis que l'écran peut toujours s'éteindre pour économiser de l'énergie. Le mode Agent ne remplace pas une action explicite du bouton d'alimentation. **Garder l'écran allumé** — l'écran ne s'éteint jamais. Les deux commutateurs sont persistants, réaffirmés au démarrage, capturent l'état système d'origine avant la première écriture et le restaurent à la désactivation — un plantage à n'importe quel endroit de la séquence ne peut pas prendre les propres écritures de l'application pour des données utilisateur.
- **Éteindre l'écran maintenant** — le moniteur s'éteint instantanément pendant que tout continue de fonctionner ; élément de menu, bouton du panneau, pastille du widget et raccourci clavier.
- **Actions du bouton d'alimentation et de fermeture du capot** — toute la plage documentée d'actions, avec des branches secteur/batterie indépendantes, reflétant la granularité propre de Windows — plus **des comportements personnalisés du capot que Windows ne sait pas du tout faire** : faire défiler les modes d'alimentation, basculer vers un mode choisi, exécuter une commande utilisateur, ou l'action native manquante *écran éteint*.
- **Automatisation de l'alimentation par application** (opt-in) : des règles comme "game.exe au premier plan → Max" avec un contrat volontairement strict — transitions uniquement, jamais de réaffirmation entre-temps, tout choix manuel gagne instantanément, le mode précédent est restauré lorsque l'application concernée par la règle quitte le premier plan.
- **Synchronisation de l'économiseur d'énergie** — Eco active l'économiseur d'énergie de Windows 11, Max le désactive, Normal n'y touche pas ; appliquée une seule fois par bascule, jamais imposé contre l'utilisateur.

**Forensique de la veille et de la batterie**

- **Mesure de la décharge en veille** en milliwattheures avec un journal en ajout seul, forensique des sources de réveil importée depuis le journal d'événements Power-Troubleshooter, et statistiques honnêtes qui respectent la quantification du micrologiciel de batterie — une session sans baisse mesurée est rapportée comme *sans baisse mesurée*, jamais comme une preuve de décharge nulle.
- **Journal de l’autonomie active sur batterie** — sessions du débranchement au rebranchement du chargeur avec temps total/actif/en veille/non observé, contexte minute par minute des watts, de la luminosité, du CPU, de l’application au premier plan et du mode d’énergie, et taux pondérés de décharge active. L’attribution de capacité est volontairement conservatrice : les trous de couverture et les chaînes de minutes traversant la veille sont exclus au lieu de devenir de fausses mesures de watts par application ou par mode.
- **Gardien de veille** — peut faire passer une longue veille sans surveillance en veille prolongée : minuteurs de réveil à usage unique armés à la suspension, veto de présence utilisateur, suppression des boucles de réveil, restauration exacte de la politique `RTCWAKE` d'origine lorsque la fonctionnalité est entièrement désactivée.
- **Corrections en un clic** — activer la veille prolongée, basculer le démarrage rapide, `PlatformAoAcOverride` là où il s'applique réellement — chacune avec détection des capacités, un consentement UAC interactif et un retour arrière exact par paramètre. Les limites matérielles (décharge alors que la machine est complètement arrêtée, charge uniquement en 12 V) sont *expliquées dans l'interface* plutôt que présentées comme réparables.

**Entretien du matériel du MiniBook X** — service optionnel, strictement subordonné au consentement

- **Télémétrie en direct de la machine** — pourcentage/santé/usure/cycles de la batterie, watts de charge/décharge, charge/fréquence/température du CPU, puissance du package, régime et rapport cyclique du ventilateur — dans le panneau et la vue d'ensemble des paramètres.
- **Limites de puissance RAPL et contrôle de la politique du ventilateur** via un protocole IPC versionné à liste blanche vers un service privilégié qui ne charge que des modules PawnIO épinglés par hachage et vérifiés par signature. La capture des références avant écriture, la vérification par relecture, le refus d'écritures étrangères et la restauration vérifiée aux valeurs d'usine sont imposés dans le code — voir la [section du service matériel](#service-de-contrôle-matériel-architecture-de-la-passe-9-déploiement-durci-de-la-passe-11) et [`docs/HW_VALIDATION_VERDICT.md`](docs/HW_VALIDATION_VERDICT.md) pour ce que recouvre exactement le terme "validé".
- **Centre de pilotes** — analyse de santé des périphériques avec explication des codes de problème, évaluation du risque du pilote graphique et canaux de téléchargement vérifiés (Microsoft Update Catalog avec charges utiles contrôlées par SHA-256 ; le paquet de pilotes d'usine résolu via le portail du fournisseur). Les téléchargements sont vérifiés avant toute décision d'installation ; l'installation reste une étape séparée et explicitement consentie.
- **Profil d'affichage expérimental à 60 Hz** — utilise les timings d'usine de la dalle et exige que la dalle interne soit le seul écran actif. Un processus distinct gère l'essai de 15 secondes et tente de restaurer 50 Hz à l'expiration. Détails et limites honnêtes dans la [section écran](#profil-de-fréquence-de-rafraîchissement-expérimental-windows-chuwi-minibook-x).

**Qualité quotidienne**

- **Contrôles système rapides dans le panneau** — commutateurs Wi-Fi/Bluetooth, curseurs de luminosité et de volume ; chaque ligne n'apparaît que lorsque la capacité existe réellement sur la machine.
- **Raccourcis clavier globaux** — enregistrement par saisie de la combinaison, détection des conflits à la fois contre les doublons internes et contre les combinaisons appartenant à d'autres applications ; chaque affectation commence vide.
- **Interface en anglais et en russe** avec détection automatique de la langue du système.
- **Accessibilité aux lecteurs d'écran par conception** — le widget expose tout son arbre de contrôles via accesskit, et chaque fonction du panneau ou des paramètres est dupliquée dans le menu natif de la zone de notification, que Windows rend lui-même de façon accessible.
- **Compagnon ThrottleStop** — configure l'installation ThrottleStop *que l'utilisateur possède déjà* pour un démarrage invisible. Jamais téléchargé, jamais intégré, une élévation UAC consentie par exécution.
- **Icônes générées procéduralement** — il n'y a aucune ressource graphique tierce nulle part.
- **Petit et discret** — un seul exécutable, build de release optimisé en taille, charge CPU au repos mesurée à zéro, diagnostics en ajout seul qui restent de l'ordre de quelques kilo-octets.

Tout ce qui précède est livré dans le build actuel. Les mécanismes exacts, les preuves négatives et la chaîne de mesure se trouvent dans les sections détaillées ci-dessous et dans `AGENT_LOG.md` — ce projet considère le mot "testé" comme une affirmation qui exige des preuves.

## Téléchargement et installation (Windows)

Les releases fournissent un installeur [Inno Setup](https://jrsoftware.org/), par exemple `minibook-toolkit-0.19.0-setup.exe`. Il s'installe uniquement pour l'utilisateur actuel — sans droits administrateur et sans invite UAC :

- fichiers dans `%LOCALAPPDATA%\Programs\minibook-toolkit`,
- raccourci du menu Démarrer dans `Programs\MiniBook Toolkit`,
- enregistrement standard de désinstallation par utilisateur ("Applications installées" dans les paramètres Windows).

L'installeur ne crée intentionnellement **pas** d'entrée de démarrage automatique : MiniBook Toolkit gère sa propre clé de registre `Run` depuis la fenêtre des paramètres (activée par défaut, autoréparatrice), de sorte que la décision reste sur un commutateur visible par l'utilisateur plutôt que dans une étape cachée de l'installeur.

**Avertissement SmartScreen.** Les binaires ne sont pas signés (pas de certificat — il s'agit d'un projet clean-room à budget zéro), donc Windows SmartScreen et certains navigateurs affichent un avertissement au premier téléchargement ou à la première exécution ("Windows a protégé votre PC" / "éditeur inconnu"). C'est attendu pour un logiciel non signé, pas un signe d'altération : vérifiez le SHA-256 publié avec la release si vous voulez une assurance, ou compilez depuis les sources — la compilation n'exige que rustup et les binutils MinGW, voir ci-dessous. La signature pourra être reconsidérée si le projet obtient un jour un certificat.

**Limite de Smart App Control.** Sur les systèmes où Windows Smart App Control est en mode application, les exécutables non signés et inconnus peuvent être bloqués complètement au lieu de déclencher seulement un avertissement. Cela concerne l'installateur ainsi que les scripts de compilation Rust fraîchement générés sur une machine de développement. Il n'existe pas d'exception prise en charge par application ; tant que le projet n'a pas de signature de confiance, ces systèmes peuvent refuser entièrement la release. Il s'agit d'une limite de distribution connue — l'installateur n'essaie pas de contourner la protection.

L'automatisation silencieuse est prise en charge avec les commutateurs Inno Setup standard (`/VERYSILENT /SUPPRESSMSGBOXES /NORESTART`). Si MiniBook Toolkit est en cours d'exécution pendant l'installation, la mise à jour ou la désinstallation, l'installeur force d'abord la terminaison des processus correspondant exactement à sa propre installation — une fermeture gracieuse est impossible parce que l'application redéfinit la fermeture de fenêtre comme un retour vers la zone de notification, et la terminaison est sûre parce que les écritures de fichiers de l'application sont atomiques et synchronisées sur disque et que les séquences interrompues de réglages d'alimentation peuvent être restaurées grâce à leurs sauvegardes persistantes. Une seconde copie de MiniBook Toolkit ailleurs sur la machine n'est jamais touchée. La désinstallation interactive demande s'il faut aussi supprimer la configuration ; la réponse par défaut (Non) conserve `%APPDATA%\minibook-toolkit\config.toml`, y compris les sauvegardes de récupération après plantage de vos réglages d'alimentation d'origine. Pour retrouver un système entièrement restauré avant la désinstallation, désactivez d'abord les fonctionnalités persistantes dans MiniBook Toolkit — mettez les deux seuils du gardien de veille à zéro afin que la sauvegarde RTCWAKE soit restaurée, et retirez le profil de fréquence de rafraîchissement s'il était installé (le remplacement EDID réside dans le registre et survit à la désinstallation) ; le désinstalleur ne peut pas effectuer ces étapes de convergence au niveau applicatif après avoir supprimé le programme.

## Mise à niveau depuis power-mode 0.10.x

MiniBook Toolkit est le même produit clean-room sous le nom introduit à la passe 11, et l'installeur conserve délibérément l'AppId Windows existant afin que Windows traite ce changement de nom comme une seule chaîne de mise à niveau/désinstallation plutôt que comme deux applications. Les nouveaux fichiers s'installent dans `%LOCALAPPDATA%\Programs\minibook-toolkit` ; après une installation réussie, l'installeur supprime l'exécutable, les fichiers de désinstallation et les raccourcis du menu Démarrer de l'ancien `%LOCALAPPDATA%\Programs\power-mode`, tout en laissant intacts les fichiers utilisateur étrangers.

La migration des données est sans perte et sûre en cas de plantage, plutôt qu'un simple renommage de la seule copie de l'utilisateur. Au premier lancement, l'application fusionne récursivement `%APPDATA%\power-mode` dans `%APPDATA%\minibook-toolkit` :

- les fichiers de destination existants l'emportent toujours — la migration n'écrase jamais un état plus récent ;
- les répertoires sont fusionnés récursivement et les fichiers source copiés ne sont supprimés qu'après que les octets de destination ont été synchronisés sur disque et vérifiés ;
- les fichiers source encore en collision restent dans l'arborescence héritée au lieu d'être silencieusement détruits ;
- les fichiers d'état conservent leurs noms et leurs octets à l'identique ; le seul renommage de fichier intentionnel est `power-mode.log` → `minibook-toolkit.log` ;
- la valeur de démarrage automatique dans HKCU `PowerMode` devient `MiniBookToolkit` après que la nouvelle valeur a été écrite ;
- les trois plans d'alimentation Windows sont renommés sur place en `MiniBook Toolkit Eco/Normal/Max`, en conservant leurs GUID existants, leurs clés de sauvegarde et tout le contenu de leurs réglages d'alimentation.

Un utilisateur migré est une mise à niveau, pas un premier démarrage : l'assistant de premier démarrage est automatiquement supprimé lorsque l'état hérité a été migré.

Le service matériel optionnel ne peut pas être migré silencieusement, car le contrôle des services exige à juste titre une élévation. Paramètres → Matériel détecte un enregistrement hérité orphelin `power-mode-hw` et propose un bouton explicite de migration/réparation. Le déploiement arrête/supprime l'ancien enregistrement, migre l'état du service `%ProgramData%\power-mode` avec les mêmes règles de fusion d'arborescence, puis installe le service durci de la passe 11. Son exécutable SCM est une copie intermédiaire placée dans `%ProgramData%\minibook-toolkit\bin\minibook-toolkit-hw.exe`, jamais la copie d'installation de l'application inscriptible par l'utilisateur.

## Fonctionnement des modes

### Windows

Le changement de mode n'utilise ni pilote, ni service, ni accès MSR, ni droits administrateur. (Les chemins séparés et explicitement déclenchés par l'utilisateur pour les corrections de veille et les nouvelles tentatives de diagnostic peuvent demander un consentement UAC normal ; le changement de mode ordinaire ne le fait jamais.) Au premier démarrage, l'application duplique de façon idempotente le plan d'alimentation Équilibré d'origine trois fois :

- `MiniBook Toolkit Eco`
- `MiniBook Toolkit Normal`
- `MiniBook Toolkit Max`

`Normal` reste un clone du plan Équilibré et sert de profil de référence/retour arrière. Eco et Max sont personnalisés au moyen de réglages `powercfg` documentés. En particulier, Eco désactive le boost du processeur (`PERFBOOSTMODE = 0`) et Max active le boost agressif (`PERFBOOSTMODE = 2`). Les branches de réglages secteur (AC) et batterie (DC) sont toutes deux écrites. Ces écritures de contenu des plans ne sont effectuées que lorsqu'un plan est absent ou que son GUID ne correspond pas au GUID enregistré dans la configuration de MiniBook Toolkit ; le démarrage normal et le changement de mode normal ne réécrivent pas les plans.

Windows possède deux contrôles d'alimentation liés mais distincts :

1. le plan d'alimentation actif hérité, et
2. la couche moderne **mode d'alimentation** de Windows 11 affichée dans Paramètres → Système → Alimentation et batterie.

Le changement de mode met les deux à jour. Le plan hérité est activé dans le processus via `PowerSetActiveScheme` depuis `powrprof.dll` (avec un repli masqué sur `powercfg /setactive`), et la couche est écrite via `PowerSetUserConfiguredACPowerMode` et `PowerSetUserConfiguredDCPowerMode` afin que les comportements sur secteur et sur batterie restent cohérents :

|| MiniBook Toolkit | plan hérité | couche Windows 11 |
|---|---|---|---|
| Eco | `MiniBook Toolkit Eco` | Meilleure efficacité énergétique (`961cc777-2547-4f9d-8174-7d86181b8a7a`) |
| Normal | `MiniBook Toolkit Normal` | Équilibré (`00000000-0000-0000-0000-000000000000`) |
| Max | `MiniBook Toolkit Max` | Meilleures performances (`ded574b5-45a0-4f42-8737-46345c09c238`) |

Les points d'entrée `powrprof` sont résolus à l'exécution avec `LoadLibraryA`/`GetProcAddress` ; aucun pilote, service, accès MSR, élévation administrateur, dépendance `windows-sys` ni code Microsoft intégré n'est utilisé. L'exécution de la bascule est déplacée vers un thread de travail de courte durée afin que la zone de notification et le widget restent réactifs pendant que le service d'alimentation Windows traite l'appel. Tous les sous-processus console restants (`powercfg`, shells de hooks) sont lancés avec l'indicateur Win32 `CREATE_NO_WINDOW`, ce qui empêche le scintillement de fenêtres console depuis le processus GUI.

Les mesures de vérification propres à la machine sont dans [`AGENT_LOG.md`](AGENT_LOG.md).

### Mode Agent et "Garder l'écran allumé" (Windows)

Les deux commutateurs sont orthogonaux aux trois modes d'alimentation et l'un à l'autre. Ils sont tous deux stockés dans le fichier de configuration et réaffirmés à chaque démarrage de l'application.

Le **mode Agent** combine deux mécanismes :

1. `SetThreadExecutionState` avec `ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_AWAYMODE_REQUIRED`, appliqué sur le thread d'interface de longue durée de l'application. L'état d'exécution est un état par thread ; l'appliquer depuis l'un des threads de travail d'alimentation de courte durée perdrait silencieusement le maintien à la sortie du thread de travail — ce placement pendant toute la durée de vie du processus est délibéré. Ce maintien est dynamique : Windows le libère automatiquement à la sortie du processus, même en cas de plantage, donc aucune fuite n'est possible. `ES_SYSTEM_REQUIRED` empêche la mise en veille par inactivité. Le mode Away a une sémantique de type best-effort pour la veille initiée de l'extérieur (écran éteint, système toujours en fonctionnement) ; il ne peut pas être validé à distance et est documenté comme tel.
2. Écritures persistantes de `LIDACTION = 0` ("ne rien faire") dans le sous-groupe d'alimentation masqué `SUB_BUTTONS`, car la fermeture du capot est un bouton matériel que l'état d'exécution ne peut pas intercepter. Les valeurs sont écrites pour AC et DC dans les trois plans `MiniBook Toolkit *` — ainsi le comportement survit aux changements de mode — ainsi que dans un plan actif étranger le cas échéant. Avant la première écriture, les valeurs d'origine par plan sont capturées dans la configuration (`windows.lid_backup` — depuis la version 2 du schéma, une table unifiée partagée avec les comportements personnalisés de fermeture du capot) ; la désactivation du commutateur les réécrit et efface la sauvegarde. Les entrées de sauvegarde ne sont jamais écrasées une fois capturées, de sorte qu'un plantage à n'importe quel endroit de la séquence ne peut pas prendre les zéros écrits par l'application pour des données utilisateur ; la convergence au démarrage termine ou réapplique l'état décrit par la configuration. Les écritures passent par `powercfg` sur des threads de travail avec `CREATE_NO_WINDOW`, puis le plan actif est réaffirmé afin que le changement s'applique immédiatement.

**Garder l'écran allumé** est purement `SetThreadExecutionState` avec `ES_DISPLAY_REQUIRED` ajouté (plus `ES_SYSTEM_REQUIRED`, car une machine endormie ne peut pas garder son écran allumé). Aucun réglage d'alimentation persistant n'est écrit et rien n'a besoin d'être restauré.

**Éteindre l'écran maintenant** diffuse `WM_SYSCOMMAND`/`SC_MONITORPOWER` avec lparam 2 — l'extinction immédiate documentée de l'écran — sans mettre le système en veille.

La machine de validation est un système S3 classique (`Standby (S3)`) ; `Standby (S0 Low Power Idle)` n'est pas pris en charge par son micrologiciel, donc aucune sémantique Modern Standby ne s'applique. La chaîne de validation comportementale (expériences de délai d'inactivité de l'écran avec surveillance des notifications de réglages d'alimentation) est consignée dans `AGENT_LOG.md`.

### Action du bouton d'alimentation (Windows)

La fenêtre des paramètres gère ce que Windows fait lorsque le bouton physique d'alimentation est pressé (`PBUTTONACTION` dans le sous-groupe d'alimentation masqué `SUB_BUTTONS`) : **Valeur système par défaut**, **Ne rien faire** (0), **Veille** (Sleep, 1), **Veille prolongée** (Hibernate, 2), **Arrêter** (Shut down, 3) ou **Écran éteint** (4) — toute la plage documentée de 0 à 4, dont l'écriture a été vérifiée sur la machine de validation. Les branches secteur et batterie sont configurées **indépendamment**, reflétant la granularité des options d'alimentation propres de Windows ; l'action de chaque branche est écrite dans les trois plans `MiniBook Toolkit *`, de sorte que le comportement survit aux changements de mode, et le plan actif est réaffirmé pour que le changement s'applique immédiatement.

L'espace utilisateur ne peut pas intercepter la pression elle-même ; le produit ne gère que l'action documentée du gestionnaire d'alimentation qui la suit. Les comportements à clics multiples ou à motif de pression sont impossibles sous Windows, et une pression longue reste une coupure forcée par le micrologiciel/EC quelle que soit la configuration. Une action personnalisée définie par l'application lors de la pression du bouton d'alimentation a été conçue et évaluée expérimentalement à la passe 7 ("action système = écran éteint, l'application capture la transition d'état de l'écran et exécute le comportement personnalisé à la place") et elle est **non implémentable** : les notifications `GUID_CONSOLE_DISPLAY_STATE` n'ont jamais été livrées ni aux fenêtres "message-only" ni aux fenêtres de premier niveau dans six variantes d'expérience, même alors que l'état d'alimentation de l'écran changeait visiblement, et les requêtes complémentaires d'état d'affichage `NtPowerInformation` retournent `STATUS_INVALID_PARAMETER` sur Windows 11 actuel — toutes les preuves négatives sont dans `AGENT_LOG.md` et la source de la sonde (`examples/displaystate_probe.rs`) est conservée dans le dépôt comme documentation expérimentale.

`System default` n'est pas un index codé en dur : c'est un état de restauration/non gestion. Avant la première écriture gérée, les valeurs AC/DC d'origine par plan sont capturées dans `windows.power_button_backup` dans la configuration (jamais écrasées une fois capturées), et choisir la valeur système par défaut les réécrit. La sauvegarde n'est effacée qu'après une restauration réussie, et la convergence au démarrage termine une restauration interrompue — la même chorégraphie de sécurité en cas de plantage que la gestion du capot en mode Agent. Les plans dont les valeurs d'origine ne peuvent pas être lues ne sont jamais écrits.

### Action de fermeture du capot (Windows)

Deux couches indépendantes, toutes deux configurées dans la fenêtre des paramètres :

**Action native du capot** (`LIDACTION`, même sous-groupe masqué `SUB_BUTTONS`) : valeur système par défaut, ne rien faire (0), veille (1), veille prolongée (2) ou arrêter (3), à nouveau avec des branches secteur/batterie indépendantes écrites dans les trois plans MiniBook Toolkit. Il n'y a volontairement **pas d'entrée Écran éteint** : `powercfg` rejette l'index 4 pour le capot comme malformé sur Windows 11 26H2 (mesuré) — utilisez le comportement personnalisé ci-dessous pour cela.

**Comportement personnalisé de fermeture du capot** — des choses que Windows ne sait pas du tout faire, implémentées en espace utilisateur sur la notification documentée de réglage d'alimentation `GUID_LIDSWITCH_STATE_CHANGE` (enregistrement prouvé au démarrage ; les événements physiques du capot suivent la sémantique documentée) :

- **Ne rien faire** — no-op explicite par souci d'exhaustivité ;
- **Faire défiler les modes d'alimentation** — chaque fermeture du capot fait avancer le mode dans le cycle Eco → Normal → Max ;
- **Basculer vers un mode** — la fermeture du capot sélectionne toujours un mode configuré ;
- **Exécuter une commande** — la fermeture du capot exécute une commande shell utilisateur (`CREATE_NO_WINDOW` comme les hooks) ;
- **Écran éteint** — l'action native manquante, réalisée par la diffusion documentée `SC_MONITORPOWER`.

Tout comportement personnalisé actif force l'action native du capot à "ne rien faire" dans chaque plan géré afin que les deux ne se cumulent jamais ; les valeurs d'origine sont d'abord capturées dans la table unifiée `windows.lid_backup` et restaurées lorsque la fonctionnalité n'est plus gérée — la même table de sauvegarde que celle partagée par le mode Agent, de sorte que les deux protections coexistent et se restaurent proprement. Les comportements personnalisés ne s'exécutent que pendant que MiniBook Toolkit lui-même fonctionne (ce sont des fonctionnalités d'espace utilisateur, honnêtement présentées comme telles dans le texte des paramètres).

### Gardien de veille/batterie (Windows)

La passe 8 ajoute une fonctionnalité de mesure et de traitement de la décharge en veille, pilotée par la détection des capacités. Elle sonde les capacités de la plateforme (`powercfg /a`, état de la veille prolongée, démarrage rapide, présence d'une batterie et réglages d'alimentation pertinents) et ne code en dur ni une révision ni un modèle de MiniBook. Le même code distingue les machines S3 classiques des machines S0 Low Power Idle/Modern Standby ; les lignes de correction ne sont affichées que lorsque leurs prérequis s'appliquent réellement.

**Mesure de la décharge.** Une fenêtre cachée de premier niveau recevant les diffusions d'alimentation enregistre de façon synchrone les points de suspension/reprise dans un journal JSON Lines en ajout seul, `sleep-journal.jsonl`, dans le répertoire de configuration. L'entrée de suspension est synchronisée sur disque avant que la machine puisse être gelée. Les points de batterie utilisent la capacité de batterie rapportée par le noyau en mWh plutôt que le pourcentage entier. L'événement EventID 1 du fournisseur Power-Troubleshooter est importé comme historique forensique parce qu'un seul événement contient les deux points d'extrémité plus l'attribution du réveil ; les lignes/événements malformés sont comptés et isolés plutôt que devinés. La décharge glissante est pondérée par durée/énergie, les sessions alimentées par secteur et celles qui gagnent de la charge sont exclues des moyennes de décharge sur batterie, les sessions classées comme veille prolongée sont exclues des statistiques de décharge S3, et `NoMeasuredDrop` n'est jamais présenté comme une preuve de décharge nulle parce que le registre de capacité est quantifié.

**Escalade.** `hibernate_after_sleep_minutes_ac` et `hibernate_after_sleep_minutes_dc` sont configurables indépendamment ; zéro signifie jamais. Les valeurs par défaut sont 0 sur secteur et 120 minutes sur batterie. Lorsque MiniBook Toolkit fonctionne et observe `PBT_APMSUSPEND`, il arme de façon synchrone un minuteur de réveil à usage unique, local au processus, pour l'échéance configurée, puis écrit l'entrée durable du journal. Après la reprise, il attend une courte fenêtre de grâce, corrèle l'événement Power-Troubleshooter, utilise les preuves directes du thread d'attente lorsqu'elles sont disponibles, et ne passe en veille prolongée que lorsque l'échéance s'est écoulée sans surveillance. Toute diffusion de reprise initiée par l'utilisateur ou entrée clavier/souris proche de la reprise ou après celle-ci annule l'escalade. Un réveil depuis la veille prolongée sans entrée utilisateur est remis en veille prolongée comme `preserve_hibernate_intent`, car le mode utilisateur ne peut pas savoir si c'est S3 ou S4 qui sera entré lorsque le minuteur est armé ; la propre mise en veille prolongée du gardien supprime le réarmement une fois, empêchant la boucle veille→réveil→veille prolongée→réveil. Chaque décision est journalisée avec des clés action/raison stables et lisibles par machine.

Windows n'autorise les minuteurs de réveil des processus que selon le réglage `RTCWAKE` du plan actif (`0` désactivé, `1` activé, `2` minuteurs importants uniquement ; les minuteurs d'application ordinaires ont besoin de `1`). Lorsque le gardien est activé, MiniBook Toolkit capture d'abord les valeurs AC/DC d'origine par plan, écrit les valeurs nécessaires et fait converger au démarrage les séquences interrompues par un plantage ou autrement. Lorsqu'il est entièrement désactivé (les deux seuils à zéro), la sauvegarde est restaurée puis effacée seulement après succès ; les sauvegardes ne sont jamais écrasées par un état plus récent appartenant à MiniBook Toolkit.

**Limite du travail actif.** Il n'existe pas d'API Windows documentée et non élevée qui énumère les demandes de disponibilité d'alimentation des autres applications. `powercfg /requests` exigeait des privilèges administrateur sur la machine de validation, et analyser son texte localisé serait fragile ; les alternatives natives non documentées sont inappropriées pour une décision de niveau utilisateur critique pour la sécurité. Le gardien utilise donc délibérément la présence utilisateur comme seul veto automatique plutôt que de prétendre savoir si un téléchargement ou une tâche d'arrière-plan est important. La veille prolongée préserve la session des applications, mais les transferts réseau et les calculs ne continuent pas pendant que la machine est en veille prolongée ; les utilisateurs qui ont besoin de tâches sans surveillance doivent garder le seuil correspondant à zéro. Ce compromis est explicite au lieu d'être caché derrière un faux détecteur d'activité.

**Forensique et rapports.** Le panneau déroulant résume la décharge moyenne, l'état/le nombre d'activations du gardien et les économies estimées explicitement contrefactuelles ; les paramètres montrent les sessions récentes plus le texte brut de diagnostic `powercfg /lastwake`, `/waketimers` et `/devicequery wake_armed`, étiqueté comme sortie Windows. Le bouton de rapport détaillé essaie d'abord `powercfg /sleepstudy` puis une trace `powercfg /energy` de cinq secondes sans élévation. Sleep Study n'est ignoré que lorsque le sondage de capacité prouve positivement que S0 Low Power Idle est indisponible ; un résultat de sondage inconnu n'est pas rebaptisé non pris en charge, donc le rapport en lecture seule est tout de même tenté. Si la génération du rapport échoue, MiniBook Toolkit demande via une invite UAC normale puis réessaie par une opération auxiliaire à périmètre fixe dans le même exécutable. Les chemins de sortie des rapports sont fixés sous le répertoire `reports` de la configuration plutôt que contrôlés par l'appelant, les fichiers HTML générés avec succès sont ouverts dans le navigateur par défaut, et un Sleep Study non pris en charge est rapporté comme non pris en charge plutôt que simulé.

**Corrections en un clic.** La veille prolongée peut être activée si elle est désactivée ; le démarrage rapide peut être basculé dans les deux sens ; `PlatformAoAcOverride=0` n'est proposé que sur les machines avec S0 Low Power Idle et sans S3 classique. Chaque correction modifiant l'état lit l'état d'origine, le persiste dans la configuration, demande un consentement UAC interactif, effectue une opération à périmètre fixe dans une copie de courte durée du même exécutable, puis relit le résultat. Le retour arrière restaure l'état exact d'origine de ce contrôle de correction — y compris l'absence d'origine de la valeur de registre AoAc — et ne recapture jamais l'écriture de MiniBook Toolkit comme état d'origine de l'utilisateur. La disponibilité de la veille prolongée et le DWORD du démarrage rapide sont des contrôles liés mais enregistrés indépendamment ; le retour arrière n'est pas un instantané de toute la machine incluant des réglages dépendants sans rapport. Lorsque la politique administrateur documentée de Microsoft `Require use of fast startup` est activée, la ligne signale cet override et ne propose pas une écriture locale de désactivation vouée à l'échec ; un retour arrière existant peut encore restaurer le DWORD local sauvegardé. Hors ces opérations, MiniBook Toolkit lui-même reste non élevé.

**Limites matérielles.** La décharge de batterie alors que la machine est complètement arrêtée et le comportement de charge uniquement en 12 V sont des propriétés matérielles/de plateforme. MiniBook Toolkit peut les mesurer et les expliquer honnêtement ; le logiciel ne peut pas les réparer, et l'interface le dit plutôt que de laisser entendre le contraire.

### Compagnon ThrottleStop (Windows)

ThrottleStop est un utilitaire freeware séparé de TechPowerUp. Il n'est pas open-source, donc ce dépôt MIT clean-room ne le télécharge, ne l'intègre, ne le copie ni ne le réimplémente jamais. Ce que MiniBook Toolkit propose est la configuration d'une installation que l'utilisateur possède déjà : zone de notification → Paramètres → **Configurer ThrottleStop pour un démarrage invisible** définit les options "Start minimized" et "Minimize on close" dans le `ThrottleStop.ini` de l'utilisateur, afin que les démarrages suivants n'affichent ni fenêtre ni bouton dans la barre des tâches — seulement l'icône de zone de notification — et que fermer la fenêtre réduise l'application au lieu de quitter.

Faits et limites :

- Les options résident dans le bit `0x80` ("Start minimized") et le bit `0x800` ("Minimize on close") des masques hexadécimaux `Options1..Options4` dans `ThrottleStop.ini`. Cette correspondance n'a été validée qu'avec **ThrottleStop 9.7**, à la fois statiquement et par validation comportementale (les preuves de validation sont dans `AGENT_LOG.md`) ; les constantes sont paramétrées dans `src/throttlestop.rs` afin qu'une future version de ThrottleStop puisse être revalidée et ajustée.
- ThrottleStop réécrit son ini lorsqu'il se termine, donc modifier le fichier pendant son exécution n'est pas fiable. Le compagnon effectue donc un cycle arrêt → patch → redémarrage et conserve une copie de sauvegarde voisine de l'ini d'avant patch. Lorsque les bits sont déjà corrects, le fichier n'est pas réécrit (`changed=false`), mais le redémarrage a tout de même lieu afin que l'état final soit uniforme.
- ThrottleStop s'exécute normalement **avec élévation**. Un processus MiniBook Toolkit ordinaire ne peut pas l'arrêter ni le redémarrer de façon fiable ; l'opération est donc déléguée à une copie de courte durée du même binaire MiniBook Toolkit lancée avec ShellExecute `runas` — un consentement UAC interactif par exécution, aucun contournement d'UAC, aucun service, aucune manipulation de jeton. MiniBook Toolkit lui-même n'a pas non plus besoin d'élévation pour quoi que ce soit d'autre.
- La détection analyse la disposition des paquets winget par utilisateur (`%LOCALAPPDATA%\Microsoft\WinGet\Packages\TechPowerUp.ThrottleStop_*`) ; d'autres emplacements d'installation peuvent être définis explicitement avec `windows.throttlestop_path` dans la configuration.
- Ne redistribuez pas `ThrottleStop.exe` ni ses fichiers de pilote dans ce dépôt ou dans ses artefacts de release.

### Synchronisation de l'économiseur d'énergie (Windows)

Windows 11 possède un **économiseur d'énergie** système (la vignette des paramètres rapides, successeur de l'économiseur de batterie) indépendant à la fois du plan hérité et de la couche mode d'alimentation. MiniBook Toolkit le synchronise avec les trois modes : **basculer en mode Eco active l'économiseur d'énergie**, **basculer en mode Max le désactive**, et **Normal ne le gère pas du tout**. La préférence est configurable par mode (`[modes.eco]`/`[modes.normal]`/`[modes.max]`, `es_preference = "on" | "off" | "none"`).

Sémantique et limites, honnêtement :

- La préférence est appliquée **exactement une fois par changement de mode réussi**. Il n'y a pas de boucle d'application continue : un basculement manuel de l'économiseur d'énergie par l'utilisateur ensuite n'est jamais écrasé jusqu'au prochain changement de mode. MiniBook Toolkit ne combat pas l'utilisateur.
- Lorsque la politique de groupe documentée de Microsoft "Enable Energy Saver to Always Be On" (`HKLM\Software\Policies\Microsoft\Power\EnergySaver`, `EnableEnergySaver`) est en vigueur, l'écriture est délibérément ignorée et le fait est journalisé, car les écritures au niveau utilisateur sont dépourvues de sens sous cette politique.
- Chaque application de la préférence est journalisée, avec relecture de l'état antérieur via trois canaux indépendants, afin que le journal montre ce que le système a réellement fait plutôt que ce que l'écriture espérait.

Le chemin d'écriture utilise une publication d'état Windows Notification Facility **non documentée** (`ntdll!RtlPublishWnfStateData` sur le nom d'état `0x41C6013DA3BC3075`, charge utile u32 LE 1 = activé / 2 = désactivé) — le même mécanisme que celui utilisé par la vignette des paramètres rapides de Windows et le même fait d'interopérabilité sur lequel l'application G-Helper s'appuie en production. Aucun code tiers n'a été copié ; le nom d'état et l'encodage de la charge utile sont des faits d'interopérabilité du système. Parce que l'API n'est pas documentée, elle peut changer dans un futur build de Windows ; le mode d'échec est bénin (un NTSTATUS non nul journalisé, toutes les autres fonctionnalités inchangées). Les canaux de lecture et l'analyse de risque complète sont documentés dans `src/energysaver.rs` et `AGENT_LOG.md`.

Linux n'a pas de surface d'économiseur d'énergie système ; la préférence y est analysée mais inerte.

### Profil de fréquence de rafraîchissement (expérimental, Windows, CHUWI MiniBook X)

La dalle du MiniBook X est livrée avec une fréquence d'usine de 50 Hz. Paramètres → Écran propose un profil optionnel à 60 Hz construit strictement à partir des **timings d'usine propres à la dalle** (1200×1920 dans les totaux 1272×2174, recadencés à 50 et 60 Hz) — aucun timing tiers ou calculé n'est jamais proposé, après que la dalle de cette machine a montré des bandes visibles sur un mode calculé "exact" pendant le développement.

La procédure est volontairement verrouillée :

1. **L'éligibilité est vérifiée en direct.** La page lit la topologie d'affichage active via l'API documentée `QueryDisplayConfig` et exige la dalle d'origine du CHUWI MiniBook X (U300) comme **seul** chemin actif — les contrôles d'installation et d'essai sont désactivés pendant qu'un second écran est dupliqué ou étendu, et le chemin de suppression de la section de récupération reste disponible afin qu'un utilisateur sur moniteur externe puisse toujours revenir à la configuration d'origine.
2. **L'installation est une action explicite en deux clics** via une copie de courte durée du même binaire, lancée avec consentement UAC. Elle écrit un seul bloc `EDID_OVERRIDE` sous l'instance de périphérique propre à la dalle, refuse si un remplacement existe déjà à cet endroit, redémarre l'adaptateur graphique, puis revérifie les octets écrits — en annulant elle-même le remplacement si la vérification échoue. Un redémarrage de pilote éteint brièvement **tous** les écrans connectés.
3. **Try 60 Hz** ferme Toolkit après confirmation. Ne gardez active que la dalle interne. Une boîte de dialogue Windows distincte vous laisse 15 secondes pour décider. Si l'image est instable, sélectionnez **Revert to 50 Hz**. Sans réponse, le processus de protection tente de restaurer 50 Hz. **This session only** ne définit aucune préférence de démarrage, mais Windows peut mémoriser le mode. **After reboots too** demande à Toolkit de restaurer 60 Hz au lancement ; la restauration à l'ouverture de session exige le démarrage automatique. Toolkit se rouvre automatiquement.
4. **Remove the Toolkit profile** vérifie la structure du registre et les deux premiers descripteurs de timing par rapport aux profils Toolkit connus, et non l'EDID entier. Il retire un remplacement reconnu et demande un redémarrage du pilote. Pour revenir à 50 Hz, utilisez d'abord **Return to stock 50 Hz**.

Limites honnêtes : le remplacement EDID **persiste après les redémarrages et après la désinstallation** jusqu'à ce qu'il soit supprimé depuis Paramètres → Écran ; retirez-le avant la désinstallation si vous voulez un système entièrement d'origine. Les modes d'affichage relèvent du micrologiciel/pilote et aucun résultat n'est garanti — si la dalle montre des bandes ou du scintillement à 60 Hz, revenez à 50 Hz, retirez le profil, et si l'image semble toujours incorrecte effectuez un arrêt complet (Maj + Arrêter après avoir enregistré votre travail). Voir la liste des limites pour le reste.

### Linux

Le backend appelle `powerprofilesctl` :

- Eco → `power-saver`
- Normal → `balanced`
- Max → `performance`

La dépendance d'exécution est `power-profiles-daemon` / `powerprofilesctl`.

## Pile technique

- Rust, édition 2021
- `tray-icon` / `muda` pour la zone de notification multiplateforme
- `eframe` / `egui` avec le moteur de rendu `glow` pour le widget flottant
- `dirs` et `toml` pour la configuration de plateforme
- `winreg` uniquement sous Windows pour la clé de registre Run par utilisateur et l'accès au registre en lecture seule/corrections
- FFI Win32 `powrprof` liée à l'exécution sous Windows pour l'activation des plans d'alimentation et de la couche ; implémentée avec la FFI `std`/`core` et sans crate supplémentaire

Le profil de release utilise `opt-level = "z"`, le LTO fin, une unité de codegen, `panic = "abort"` et la suppression des symboles. La priorité est donnée à la taille plutôt qu'à la vitesse maximale de rendu de l'interface parce que l'application est pilotée par événements et quasi sans charge de calcul.

## Compilation

### Prérequis Windows

Le projet cible `stable-x86_64-pc-windows-gnu` et n'a **pas besoin de Visual Studio**.
Il a en revanche besoin d'un ensemble de binutils MinGW suffisamment complet dans `PATH`, et c'est
une exigence réelle et facile à manquer :

1. Installez rustup avec la chaîne d'outils GNU :

   ```powershell
   rustup install stable-x86_64-pc-windows-gnu
   ```

2. **Le répertoire MinGW autonome de rustup ne suffit pas à lui seul.**
   Il fournit `dlltool.exe`, `ld.exe` et `gcc`, mais **pas `as.exe`**. `dlltool`
   invoque l'assembleur à l'exécution pendant la génération des bibliothèques
   d'importation `windows_x86_64_gnu`, donc l'étape de liaison échoue sur une
   machine neuve avec une erreur `dlltool ... CreateProcess`. Il vous faut une
   installation complète de binutils — le paquet MSYS2
   `mingw-w64-x86_64-binutils` est la source de référence.

   Installez soit [MSYS2](https://www.msys2.org/) puis exécutez
   `pacman -S mingw-w64-x86_64-binutils` (son `C:\msys64\mingw64\bin` contient
   alors tout le nécessaire), **soit** utilisez le script du dépôt, qui télécharge
   exactement les mêmes paquets directement depuis `repo.msys2.org` sans
   installation MSYS2 et les extrait dans le répertoire `target\tools\` ignoré par git :

   ```powershell
   powershell -ExecutionPolicy Bypass -File scripts\setup-windows-build.ps1
   ```

   Le script utilise seulement le `tar.exe` intégré à Windows (qui lit les paquets
   pacman compressés en zstd) et met en cache les paquets téléchargés, donc le
   réexécuter est peu coûteux. C'est exactement la configuration utilisée sur la
   machine de développement ; les versions précises des paquets et l'analyse des
   dépendances DLL d'exécution sont consignées dans `AGENT_LOG.md`. Le script
   compile aussi le minuscule shim de préprocesseur relais
   (`scripts/rcpp-shim.rs`) dont GNU `windres` a besoin sur une machine sans
   compilateur C afin que la ressource de version Windows (propriétés du fichier →
   Détails) puisse être incorporée ; sans lui, le build réussit quand même,
   simplement sans métadonnées de version.

3. Compilez avec cargo et les binutils dans `PATH` :

   ```powershell
   $env:PATH = "$PWD\target\tools\rcpp-shim;" +
     "$env:USERPROFILE\.cargo\bin;" +
     "$PWD\target\tools\msys2-binutils\extracted\mingw64\bin;" +
     $env:PATH
   cargo build --release
   ```

   Avec une installation MSYS2 complète, utilisez `C:\msys64\mingw64\bin` au lieu
   du chemin `target\tools\...`. Tout shell qui résout déjà `as.exe`/`dlltool.exe`
   n'a besoin de rien d'autre que :

   ```powershell
   cargo build --release
   ```

L'exécutable unique est :

```text
target\release\minibook-toolkit.exe
```

### Vérification de compilation Linux

```bash
rustup target add x86_64-unknown-linux-gnu
cargo check --target x86_64-unknown-linux-gnu
```

Les builds Linux natifs avec interface graphique peuvent en outre exiger des bibliothèques de développement système requises par la pile de plateforme. Le crate sélectionne le backend de zone de notification KSNI en pur Rust, donc les bibliothèques de développement GTK ne sont pas requises par `tray-icon` lui-même.

## Exécution

```powershell
.\target\release\minibook-toolkit.exe
```

L'application est un processus de zone de notification. Elle ne requiert ni terminal ni élévation administrateur.

## Tests et génération des ressources

```powershell
cargo test
cargo run --release --example generate_icons
```

L'exemple régénère les fichiers PNG dans `assets/` à partir de la même géométrie vectorielle utilisée à l'exécution.

## Configuration

Le chemin de configuration par défaut suit la convention de configuration de la plateforme. Sous Windows, il est normalement :

```text
%APPDATA%\minibook-toolkit\config.toml
```

Exemple :

```toml
schema_version = 8
autostart = true
show_widget = false
widget_always_on_top = false
widget_x = 120.0
widget_y = 80.0
agent_mode = false
keep_screen_on = false

# Seuils d'escalade du gardien de veille/batterie en minutes. Zéro signifie jamais.
hibernate_after_sleep_minutes_ac = 0
hibernate_after_sleep_minutes_dc = 120

# Actions du bouton d'alimentation et de fermeture native du capot, par branche.
# "system_default" signifie non géré : rien n'est écrit, et les originaux
# sauvegardés sont restaurés.
power_button_action_ac = "system_default"
power_button_action_dc = "system_default"
lid_action_ac = "system_default"
lid_action_dc = "system_default"

# Comportement personnalisé de fermeture du capot (espace utilisateur, actif
# pendant que MiniBook Toolkit fonctionne) :
# system_default / do_nothing / cycle_modes / switch_mode / run_command /
# display_off. lid_custom_mode est le slug de mode pour switch_mode,
# lid_custom_command la commande shell pour run_command.
lid_custom_action = "system_default"
lid_custom_mode = "normal"
lid_custom_command = ""

# Quelles lignes de données en direct sont affichées par le panneau et le widget. Toutes
# valent true par défaut. Les lignes détaillées batterie/GPU/mémoire sont
# réservées au panneau ; le widget compact conserve volontairement son résumé
# plus petit batterie + CPU.
[display]
battery_percent = true
watts = true
time_remaining = true
cpu_load = true
cpu_freq = true
battery_details = true
gpu = true
memory = true
effective_state = true
hardware_telemetry = true

# Synchronisation de l'économiseur d'énergie par mode. Valeurs par défaut
# affichées ; "none" signifie que le mode ne touche jamais l'économiseur
# d'énergie système.
[modes.eco]
es_preference = "on"

[modes.normal]
es_preference = "none"

[modes.max]
es_preference = "off"

[windows]
eco_scheme = "..."
normal_scheme = "..."
max_scheme = "..."
# Chemin explicite optionnel vers ThrottleStop.exe lorsqu'il n'est pas installé
# dans la disposition de paquets winget par utilisateur. Seulement une
# substitution de détection ; jamais intégré.
# throttlestop_path = "C:\\Tools\\ThrottleStop\\ThrottleStop.exe"
# Rempli automatiquement pendant que le mode Agent ou un comportement
# personnalisé du capot force LIDACTION à zéro, ou qu'une action native de
# capot gérée est en vigueur ; valeurs AC/DC d'origine du capot par plan en
# attente de restauration. Normalement absent/vide.
# [windows.lid_backup]
# 05923c5a-.... = [1, 1]
# Même idée pour l'action gérée du bouton d'alimentation.
# [windows.power_button_backup]
# 05923c5a-.... = [4, 1]
# Et pour les écritures persistantes de délai de veille du mode Agent.
# [windows.agent_sleep_backup]
# 05923c5a-.... = [900, 600]
# Valeurs RTCWAKE AC/DC d'origine par plan pendant que le gardien de veille a
# besoin de minuteurs de réveil ordinaires. Normalement absent/vide.
# [windows.rtcwake_backup]
# 05923c5a-.... = [1, 0]
# État du profil de fréquence de rafraîchissement, géré par Paramètres → Écran
# et normalement absent. boot_hz = 60 réapplique une fréquence confirmée au
# démarrage de Toolkit uniquement — Windows peut aussi mémoriser le dernier
# mode indépendamment.
# [display_unlock]
# installed_family = "factory"
# confirmed_rates = [60]
# boot_hz = 0
# Originaux exacts d'avant écriture pour les corrections de veille. Ces champs
# sont gérés par le protocole interface/auxiliaire et sont normalement absents.
# La paire AoAc distingue "aucune sauvegarde n'existe" de "la valeur de registre
# n'existait pas à l'origine".
# remediation_hibernate_original_enabled = false
# remediation_fast_startup_original_enabled = true
# remediation_aoac_original_present = true
# remediation_aoac_original_value = 0

[hooks]
on_eco = "C:\\Tools\\quiet-profile.cmd"
on_normal = ""
on_max = "C:\\Tools\\cooling-profile.cmd high"
```

Les hooks sont des commandes shell optionnelles contrôlées par l'utilisateur, exécutées après un changement de mode réussi. Ils constituent le point d'extension pour les outils OEM ou les utilitaires avancés. Sous Windows, le shell du hook est lancé avec `CREATE_NO_WINDOW`, donc un hook n'ouvre pas de fenêtre console qui clignote. (L'accès matériel dans MiniBook Toolkit lui-même n'existe que via le service matériel séparé de la passe 9, explicitement subordonné au consentement et décrit ci-dessous — jamais via les hooks, jamais sans élévation, jamais silencieusement.)

Le TOML invalide n'est pas silencieusement ignoré : il est déplacé sous le nom `config.toml.bad` et les valeurs par défaut sont utilisées.

### Utiliser les hooks avec ThrottleStop

Le compagnon décrit ci-dessus couvre le cas courant — faire démarrer de façon invisible une installation ThrottleStop existante. L'orchestration de processus dépendant du mode reste disponible via les hooks si vous la souhaitez : installez ThrottleStop vous-même, conservez sa configuration dans son propre `ThrottleStop.ini`, et laissez MiniBook Toolkit démarrer ou arrêter cette installation séparée lorsque les modes changent.

Exemple (adaptez le chemin et choisissez vous-même les modes) :

```toml
[hooks]
# Démarrer l'installation ThrottleStop séparée de l'utilisateur lorsque Eco est sélectionné.
on_eco = "start \"\" \"C:\\Tools\\ThrottleStop\\ThrottleStop.exe\""

# L'arrêter dans les autres modes. `exit /b 0` rend un processus déjà absent
# sans effet au lieu d'en faire un échec de hook.
on_normal = "taskkill /IM ThrottleStop.exe /F >nul 2>&1 & exit /b 0"
on_max = "taskkill /IM ThrottleStop.exe /F >nul 2>&1 & exit /b 0"
```

Remarques :

- Ceci est seulement un exemple d'orchestration de processus, pas un profil thermique ou de tension recommandé.
- Les hooks s'exécutent sans élévation, comme MiniBook Toolkit lui-même. Démarrer ou tuer un ThrottleStop élevé depuis un hook est limité par les permissions Windows ; l'auxiliaire élevé et consenti du compagnon existe précisément à cause de cette limite. Pour une élévation sans surveillance, utilisez les instructions officielles du Planificateur de tâches en dehors de MiniBook Toolkit.

## Service de contrôle matériel (architecture de la passe 9, déploiement durci de la passe 11)

La passe 9 ajoute une couche optionnelle de contrôle matériel strictement subordonnée au consentement pour le Chuwi MiniBook X (Intel U300). Elle existe sous la forme d'un service Windows privilégié séparé, architecturalement isolé de l'application de zone de notification :

```
unprivileged tray UI  →  ACL'd named pipe (strict versioned whitelist protocol)
                      →  minibook-toolkit-hw service  →  signed PawnIO driver  →  EC / MSR
```

Propriétés de sécurité et de sûreté, imposées dans le code plutôt que dans la documentation :

- **Aucun accès matériel arbitraire ne traverse le canal nommé.** Le protocole est une liste blanche fixe d'opérations versionnées avec un cadrage strict à longueur bornée ; la DACL du canal accorde l'accès complet à SYSTEM/Administrators et la lecture/écriture aux utilisateurs locaux authentifiés, les clients distants étant rejetés. Une entrée malformée ferme la connexion.
- **Seuls les modules PawnIO amont épinglés par hachage et vérifiés par signature sont chargés.** La vérification de signature imposée par le pilote a fait l'objet d'un test négatif en direct : un blob de module modifié d'un seul bit est rejeté avec `STATUS_INVALID_SIGNATURE (0xC000A000)`.
- **L’amorçage des prérequis est explicite, épinglé et limité à un seul consentement.** Le clic Deploy télécharge d’abord, dans le processus non privilégié, exactement deux artefacts amont épinglés — l’installateur PawnIO 2.2.0 et l’archive des modules signés 0.2.12 —, vérifie leurs hachages SHA-256 et n’extrait que `IntelMSR.bin`, `LpcACPIEC.bin` et la notice amont `COPYING`. Une invite UAC exécute ensuite une opération auxiliaire fermée qui traite le répertoire de staging local comme une entrée hostile, revalide chaque octet, n’installe PawnIO que si le service du pilote est absent, ne met jamais à jour/ne dégrade/ne répare/ne supprime une installation PawnIO existante, écrit des copies durcies des modules et déploie le service. PawnIO est traité comme un pilote noyau partagé et n’est pas non plus supprimé ensuite par MiniBook Toolkit. Les URL et hachages exacts sont des constantes dans `src/hwbootstrap.rs` ; la fin est vérifiée indépendamment par l’état SCM, l’identité exacte du service/protocole, les hachages finaux des modules et un aller-retour de capacités, sans faire confiance à la seule sortie du helper.
- **Les limites de puissance RAPL** (PL1/PL2/fenêtre par mode, configurables par l'utilisateur) implémentent la capture unique de la référence d'usine avant toute écriture, la vérification par relecture de chaque écriture, le refus de conflit en cas d'écriture étrangère (les écritures sont refusées catégoriquement pendant que ThrottleStop fonctionne), la restauration vérifiée aux valeurs d'usine à la réinitialisation/à l'arrêt, et une revérification après reprise. Des preuves de référence corrompues désactivent les écritures au lieu d'être écrasées.
- **Le contrôle du ventilateur** (classes de politique Auto/Quiet/Balanced/Performance — le rapport cyclique brut n'est représentable nulle part au-dessus du contrôleur) implémente l'architecture complète de possession : un marqueur durable de possession créé en mode création-exclusive avant la première écriture matérielle, lecture-modification-écriture d'exactement un bit de contrôle, écritures de rapport cyclique confinées à l'ensemble validé (zéro ou 20–88, qualifié en direct à la passe 13), rampe bornée +2/−1 qui n'entre jamais dans la plage basse non validée, forçage d'urgence thermique piloté par la température MSR indépendante du package (jamais par l'octet EC seul), écritures vérifiées par relecture, détection d'écritures étrangères qui libère au lieu de combattre, libération fail-closed en cas de perte de capteur ou de violation d'invariant, libération idempotente bornée avec preuve `release_pending`, réconciliation au démarrage de l'état orphelin, et flux de récupération supervisée explicitement confirmé par l'utilisateur pour une possession étrangère. Les transitions d'alimentation libèrent avant la veille dans le budget d'événement d'alimentation et revérifient après la reprise.
- **Défense en profondeur sous le contrôleur :** le chemin d'écriture EC côté service met sur liste blanche exactement deux registres, quoi que demande n'importe quelle couche supérieure ; le chemin d'écriture MSR en met exactement un.
- **Durcissement du déploiement de la passe 11 :** le Service Control Manager n'exécute jamais la copie située dans le répertoire d'application inscriptible par l'utilisateur. Le déploiement place l'image d'exécution en zone intermédiaire sous `%ProgramData%\minibook-toolkit\bin\minibook-toolkit-hw.exe`, pointe l'enregistrement du service vers cet endroit, supprime également l'image d'exécution lors de la suppression consentie du service, et refuse le déploiement lorsqu'un enregistrement hérité impossible à supprimer laisserait deux courtiers se disputer le même matériel.
- **Le rétroéclairage du clavier est un résultat négatif honnête :** l'investigation a établi que le contrôle réside dans la mémoire interne I2EC validée seulement sur la plateforme sœur N150, que même l'observation en lecture seule exige des écritures de configuration SuperIO, et que le module signé d'origine qui les autorise est trop permissif pour la production. La capacité rapporte `NotProbed` avec sa cause au lieu de prétendre à une prise en charge.

**Fallback hors-ligne/manuel des artefacts.** Le téléchargement est explicite, mais il ne doit pas nécessairement être effectué par l’application elle-même. Si GitHub est inaccessible depuis la machine, téléchargez les fichiers exacts épinglés ailleurs, vérifiez les hachages de `src/hwbootstrap.rs`, placez-les sous les noms `PawnIO_setup.exe` et `release_0_2_12.zip` dans `%TEMP%\minibook-toolkit-pawnio-bootstrap`, puis cliquez sur Deploy. Les fichiers de cache dont le hachage correspond sont réutilisés ; les divergences sont supprimées ou refusées. Si PawnIO est déjà installé, le fichier d’installation n’est pas requis.

**Limite de validation de 0.18.0.** L’amorçage à un seul UAC a été validé en conditions réelles comme réparation/mise à jour sur un U300 où PawnIO 2.x était déjà installé : l’installateur épinglé ne s’est correctement pas exécuté, les hachages finaux des modules correspondaient, le binaire du service a été remplacé par 0.18.0 et la vérification SCM/modules/IPC a réussi. Une première installation sur une machine totalement dépourvue de PawnIO reste la seule branche non testée.

**État de validation, honnêtement :** le chemin matériel privilégié a été validé en direct sur le MiniBook X avant le changement de nom ; la matrice de preuves complète est dans `docs/HW_VALIDATION_VERDICT.md`. L'application de la vérification des signatures PawnIO, la télémétrie MSR, l'écriture/relecture/restauration RAPL, le refus de conflit avec ThrottleStop, les lectures EC, le cycle de vie du service et les mécanismes de possession/rampe/libération du ventilateur ont tous réussi une validation contrôlée sur matériel. Le contrôle soutenu du ventilateur est honnêtement **partiel/avec contention de la plateforme** : lorsque la gestion thermique du micrologiciel s'est réaffirmée pendant la validation, le contrôleur a correctement refusé de combattre, a libéré la possession, a vérifié le contrôle automatique et a rapporté l'événement. La passe 11 a changé l'identité et le chemin de déploiement du service. La chaîne d'installation/mise à jour/désinstallation rebaptisée a ensuite été validée empiriquement sur la machine de production (passe 25, preuves dans `AGENT_LOG.md`) : installation silencieuse à partir de zéro, protection par correspondance exacte de chemin des copies étrangères, terminaison lors d'une mise à jour sur application en cours d'exécution, avec restauration bit à bit de la charge utile, et désinstallation silencieuse avec nettoyage complet ont toutes réussi. Deux chemins restent honnêtement non validés : la migration de l'ancien power-mode (exige une installation de référence antérieure au changement de nom, préparée pour le test, qui n'existe plus sur la machine de validation) et l'UX interactive des pages de l'assistant.

## Limites et problèmes connus

- La détection de mode Windows en dehors des trois plans `MiniBook Toolkit *` est une heuristique de présentation. Cliquer sur un mode effectue toujours une bascule explicite.
- Le mode Agent, garder l'écran allumé et l'extinction immédiate de l'écran sont implémentés pour Windows. Sous Linux, les commutateurs sont enregistrés mais n'ont actuellement aucun effet ; les verrous d'inhibition logind sont l'implémentation future naturelle.
- Le chemin physique de fermeture du capot ne peut pas être prouvé à distance : fermer le capot exige quelqu'un devant la machine. Ce que la passe 7 prouve, c'est toute la chaîne jusqu'à la pression physique exclue : réussite de l'enregistrement pour `GUID_LIDSWITCH_STATE_CHANGE` au démarrage, tests unitaires exacts à l'octet de l'analyseur de diffusion, application et relecture dans tous les plans des actions natives par branche ainsi que de la résolution forçant "ne rien faire", et cycles complets de sauvegarde/restauration ramenant chaque plan — y compris un plan étranger sans rapport — à son état exact d'origine (preuves complètes dans `AGENT_LOG.md`). Le comportement de bout en bout du capot lui-même suit la sémantique documentée de `powercfg`/des notifications de réglages d'alimentation.
- `ES_AWAYMODE_REQUIRED` est accepté sans erreur, mais son effet réel (convertir une veille initiée de l'extérieur en fonctionnement écran éteint) ne peut pas être validé sans mettre délibérément la machine en veille, ce qui est irrécupérable dans une session distante.
- Le bouton physique d'alimentation ne peut pas être pressé dans une session de validation distante. Ce qui est prouvé est le réglage `PBUTTONACTION` relu depuis l'extérieur pour chaque valeur prise en charge dans chaque plan MiniBook Toolkit ; le comportement réel de pression suit la sémantique Windows documentée, et une pression longue reste une coupure forcée par le micrologiciel/EC quelle que soit la configuration.
- L'action du bouton d'alimentation, les actions de fermeture du capot et le compagnon ThrottleStop sont des fonctionnalités Windows ; leurs éléments de menu sont désactivés sous Linux. Sous Linux, le bouton d'alimentation et le capot appartiennent à systemd-logind (`HandlePowerKey`/`HandleLidSwitch` dans `/etc/systemd/logind.conf`), ce qui exige de modifier un fichier de configuration système en root — hors de la portée de niveau utilisateur de cet utilitaire, par conception.
- La lecture en watts est l'estimation de charge/décharge du micrologiciel de batterie, pas un wattmètre système en direct. Mesuré sur la machine de la passe 7 (Windows 11 26H2, Intel U300) : sur secteur, la valeur est la télémétrie du contrôleur de charge mise à jour par paliers uniquement lorsque le registre de capacité change — environ toutes les 15–30 s pendant une charge à 7 W ou plus, toutes les quelques minutes dans la zone de charge dégressive proche de la batterie pleine — et elle ne répond pas à la charge CPU sur secteur dans une fenêtre de stress de 20 s. Une lecture nulle ou sans direction signifie "le micrologiciel ne fournit pas de donnée" et masque la valeur plutôt que d'afficher un zéro trompeur. Le chemin de décharge n'a pas pu être mesuré à distance (la machine était reliée au secteur chaque fois qu'elle était observée) ; la gestion du signe suit la sémantique documentée et est fondée sur la magnitude, donc les deux conventions de micrologiciel produisent un affichage correct. L'interface des paramètres porte elle-même une forme abrégée de cette mise en garde à côté du commutateur.
- Une action personnalisée définie par l'application pour le bouton d'alimentation n'est pas implémentable sur Windows actuel : l'expérience de la passe 7 (documentée dans `AGENT_LOG.md`, source de la sonde conservée dans `examples/displaystate_probe.rs`) a montré que les notifications `GUID_CONSOLE_DISPLAY_STATE` ne sont jamais livrées même lorsque l'état d'alimentation de l'écran change, donc le mécanisme conçu pour "capturer la transition d'extinction d'écran" n'a aucune source d'événement. Les comportements de bouton d'alimentation à clics multiples ou motifs de pression restent impossibles comme avant.
- La correspondance des bits ini du compagnon ThrottleStop n'est validée qu'avec ThrottleStop 9.7 et doit être revalidée avant utilisation avec d'autres versions. Elle exige un consentement UAC interactif par exécution et ne peut pas fonctionner sans surveillance. La détection automatique couvre la disposition de paquets winget par utilisateur ; les autres emplacements d'installation nécessitent `windows.throttlestop_path`.
- Le gardien de veille/batterie n'est implémenté que pour Windows. Il ne peut armer une escalade que pour une transition de veille qu'il observe pendant que MiniBook Toolkit fonctionne ; l'importation du journal d'événements peut reconstruire l'historique mais ne peut pas armer rétroactivement un minuteur. Les minuteurs de réveil sont des mécanismes de plateforme de type best-effort, exigent que la politique `RTCWAKE` du plan autorise les minuteurs ordinaires, et ne sont pas des garanties temps réel précises.
- Le seul veto automatique de préservation du travail du gardien est la preuve d'une entrée utilisateur ou d'une reprise. Comme documenté ci-dessus, il n'existe pas de requête documentée, fiable et non élevée du travail actif global ; les téléchargements et les calculs ne continuent pas pendant la veille prolongée, donc les utilisateurs de tâches sans surveillance doivent mettre le seuil pertinent à zéro.
- La précision de la décharge est bornée par la quantification de capacité du micrologiciel de batterie et sa cadence de mise à jour. Une session sans baisse mesurée de capacité est étiquetée honnêtement comme sans baisse mesurée, pas comme une consommation nulle.
- Sleep Study est intrinsèquement un rapport Modern Standby et on s'attend à ce qu'il soit indisponible ou vide dans la configuration S3 classique de la machine de validation. Le rapport Energy est une véritable trace courte de diagnostic du noyau, de préférence exécutée au repos ; il peut exiger un consentement UAC, et l'ouverture du HTML résultant dépend de l'association de navigateur de la machine.
- Les écritures de correction de veille sont des actions explicites rares, pas une application continue des réglages. Chacune exige un consentement UAC interactif ; la correction AoAc exige aussi un redémarrage pour prendre effet. Le retour arrière restaure l'état enregistré d'avant écriture mais ne peut pas annuler un redémarrage que l'utilisateur a déjà effectué.
- La décharge de batterie à l'arrêt complet et la charge uniquement en 12 V sont des limites matérielles/de plateforme, pas des défauts logiciels que MiniBook Toolkit peut réparer.
- La validation de la passe 8 est volontairement conservatrice : les analyseurs, la reconstruction du journal, les décisions, la correspondance des sauvegardes et la sérialisation auxiliaire sont testés unitairement, et des expériences contrôlées antérieures ont validé la chaîne de preuves d'escalade réveil/veille prolongée. Un test contrôlé final approuvé par l'utilisateur du flux complet de correction/retour arrière piloté par l'interface reste en attente ; il est documenté dans `AGENT_LOG.md` au lieu d'être silencieusement traité comme terminé.
- Les contrôles matériels exigent le profil Windows U300 pris en charge. Les tests en direct ont couvert la prise de contrôle et la libération du ventilateur, pas un contrôle soutenu garanti contre l'intervention du micrologiciel. Voir `docs/HW_VALIDATION_VERDICT.md`.
- Le profil de fréquence de rafraîchissement est réservé à Windows et limité à une dalle reconnue d'origine de CHUWI MiniBook X (U300). Ses données de registre `EDID_OVERRIDE` **persistent après les redémarrages et après la désinstallation** jusqu'à leur suppression depuis Paramètres → Écran — réinstaller MiniBook Toolkit puis utiliser Supprimer reste le chemin de nettoyage pris en charge. Les modes d'affichage relèvent du micrologiciel/pilote : MiniBook Toolkit vérifie ce qu'il écrit et propose un essai encadré avec retour automatique à 50 Hz, mais il n'y a **aucune garantie de sécurité matérielle** — des artefacts visibles signifient arrêter les essais, revenir à 50 Hz et retirer le profil.
- Mettre à jour l'application de zone de notification ne remplace pas l'image intermédiaire du service matériel dans `%ProgramData%` ; les mises à jour et la suppression du service sont des étapes séparées subordonnées au consentement dans Paramètres → Matériel.
- Linux a une couverture de compilation mais aucune validation matérielle à l'exécution dans cet espace de travail.
- Le chemin de démarrage automatique après reconnexion est créé et inspectable, mais une validation complète de redémarrage/reconnexion ne faisait pas partie des tests de la machine de développement sauf mention explicite dans `AGENT_LOG.md`.
- Le widget flottant utilise une fenêtre OpenGL (`glow`). Des pilotes OpenGL très anciens ou défectueux peuvent empêcher son ouverture ; la zone de notification reste l'interface principale. Avec cette combinaison Windows/winit, la taille et la position initiales de fenêtre demandées via le constructeur de viewport sont abandonnées à la création ; MiniBook Toolkit les réaffirme toutes deux après le démarrage, ce qui est vérifié empiriquement mais peut interagir avec des configurations multi-écrans DPI inhabituelles.
- La synchronisation de l'économiseur d'énergie écrit via une publication d'état WNF non documentée. C'est le même mécanisme que celui utilisé par la vignette des paramètres rapides et il est éprouvé sur le terrain par G-Helper, mais Microsoft peut le changer sans préavis ; un échec est journalisé et ne casse jamais le changement de mode lui-même. Le `SystemStatusFlag` documenté de `GetSystemPowerStatus` ne reflète pas l'engagement moderne de l'économiseur d'énergie sur secteur (mesuré sur la machine de validation), donc le produit lit à la place l'override utilisateur dans le registre et le canal d'état effectif du noyau.
- L'effet d'économie d'énergie d'Eco dépend de la configuration propre de l'économiseur d'énergie de la machine (coefficient de luminosité, etc.) ; MiniBook Toolkit ne fait que basculer l'état système, il ne définit pas ce que fait l'économiseur d'énergie.
- La mémoire au repos mesurée sur la machine Windows de validation était marginale : 50,09 Mio de mémoire privée (82,8 Mio de working set), légèrement au-dessus de l'objectif strict de 50 Mio du produit même si la charge CPU au repos mesurée était nulle. Ceci est documenté en toute transparence dans `AGENT_LOG.md`.
- L'accessibilité est volontairement stratifiée : le widget expose tout son arbre de contrôles aux lecteurs d'écran via accesskit (mesuré), tandis que le panneau déroulant et la fenêtre de paramètres sont des *viewports enfants* egui pour lesquels eframe 0.38 n'initialise aucun adaptateur d'accessibilité (`init_accesskit` ne s'exécute que pour le viewport racine — vérifié dans la source du framework). Chaque fonction du panneau et des paramètres est donc dupliquée dans le menu natif de la zone de notification, que Windows lui-même rend de façon accessible ; les utilisateurs de lecteurs d'écran ne perdent aucune fonctionnalité, seulement la présentation en fenêtre personnalisée.
- Les plans MiniBook Toolkit sont des copies personnalisées fidèles, pas des clones bit à bit des plans Windows d'origine (le plan Équilibré d'origine conserve par exemple une luminosité différente) ; une bascule externe vers un plan étranger est affichée honnêtement comme un état personnalisé.

## Feuille de route

- Validation à l'exécution sur une ou plusieurs distributions Linux.
- Notifications Windows natives optionnelles pour les bascules ayant échoué.
- Validation à l'exécution de la branche normale d'escalade S3 et du retour arrière de correction dans le cadre d'un test d'alimentation contrôlé approuvé par l'utilisateur.
- Langues d'interface supplémentaires (l'infrastructure de localisation est pilotée par les données).

## Auteur

Construit et maintenu par [geladons](https://github.com/geladons) comme projet communautaire clean-room sous licence MIT — développé itérativement avec des agents IA et validé sur un vrai CHUWI MiniBook X (U300) ; le journal de mesures complet est dans [`AGENT_LOG.md`](AGENT_LOG.md).

## Licence

MIT. Voir [`LICENSE`](LICENSE).
