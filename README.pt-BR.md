# MiniBook Toolkit

[English](README.md) · [Русский](README.ru.md) · [Deutsch](README.de.md) · [Español](README.es.md) · [Français](README.fr.md) · **Português** · [中文](README.zh.md) · [日本語](README.ja.md)

[![Latest release](https://img.shields.io/github/v/release/geladons/minibook-toolkit?logo=github&label=release&color=2878d0)](https://github.com/geladons/minibook-toolkit/releases/latest)
[![Total release downloads](https://img.shields.io/github/downloads/geladons/minibook-toolkit/total?label=downloads&color=13865c&cacheSeconds=300)](https://github.com/geladons/minibook-toolkit/releases)
[![GitHub stars](https://img.shields.io/github/stars/geladons/minibook-toolkit?logo=github&label=stars&color=e5aa24&cacheSeconds=300)](https://github.com/geladons/minibook-toolkit/stargazers)

[![Licença: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Plataforma: Windows · Linux](https://img.shields.io/badge/platform-Windows%20%C2%B7%20Linux-lightgrey.svg)](#status)
[![Rust: edição 2021](https://img.shields.io/badge/rust-edition%202021-orange.svg)](#tecnologias)

**O centro de controle que o CHUWI MiniBook X nunca recebeu de fábrica — modos de energia, análise forense do consumo da bateria durante a suspensão, telemetria de ventilador e bateria, cuidado com a tela — em um único e pequeno aplicativo de bandeja sem drivers. Ele também funciona em qualquer PC com Windows como um alternador rápido de modos de energia Eco / Normal / Max.**

<p><img src="docs/screenshots/panel.png" height="540" alt="Painel desdobrável: cartões de modo, controles rápidos do sistema, telemetria ao vivo de bateria/CPU/ventilador"></p>

## Status

Implementação clean-room do zero, `0.19.0`, licenciada sob MIT, sem código ou recursos de produtos de terceiros. Windows é a plataforma principal testada — desenvolvido e validado em um CHUWI MiniBook X (Intel U300) real usado diariamente, com cada medição observável externamente registrada em [`AGENT_LOG.md`](AGENT_LOG.md). O backend de Linux está implementado contra `power-profiles-daemon` e passa por verificação de compilação, mas ainda não foi executado em hardware Linux físico. **527 testes automatizados aprovados.** O instalador 0.19.0 foi testado sobre uma cópia do aplicativo em execução.

## Capturas de tela

O painel desdobrável é ancorado à borda da bandeja por meio do documentado `Shell_NotifyIconGetRect` — clique com o botão direito no ícone. O clique esquerdo abre a central de controle; Shift+clique direito abre o menu clássico de fallback. A telemetria ao vivo (watts da bateria, CPU, rpm do ventilador) só é atualizada enquanto o painel está visível; em telas com pouca altura e muita largura, o painel se reorganiza em duas colunas conforme a escala de texto atual do Windows:

<table>
<tr>
<td><img src="docs/screenshots/widget.png" alt="Widget flutuante"></td>
<td><img src="docs/screenshots/settings-overview.png" alt="Visão geral das configurações com status ao vivo da máquina" width="510"></td>
</tr>
<tr>
<td align="center"><em>O widget flutuante sem bordas: três botões de modo, linha compacta de dados ao vivo, chips de Agent / Screen / Display-off.</em></td>
<td align="center"><em>Configurações → Visão geral: status ao vivo da máquina, inicialização automática, idioma — uma janela para tudo, sem edição de TOML.</em></td>
</tr>
</table>

![assistente de primeira execução](docs/screenshots/onboarding.png)

*Instalações genuinamente novas recebem um assistente de primeira execução exibido uma única vez: uma varredura honesta e somente leitura da máquina, sem ativação oculta, que pode ser ignorada a qualquer momento. Ele nunca reaparece depois de concluído — e nunca aparece em instalações atualizadas.*

## O que ele faz

**Controle de energia — sem driver, sem serviço, sem direitos de administrador**

- **Três modos de energia — Eco / Normal / Max** — a um clique no painel da bandeja, no widget flutuante, por atalhos de teclado ou pelo menu clássico. Tanto o plano de energia clássico *quanto* a camada moderna de modo de energia do Windows 11 são alternados juntos; chamadas sensíveis à latência são executadas dentro do processo, fora do thread da interface.
- **Estado efetivo honesto.** Uma alteração externa do plano de energia (pelo próprio Windows ou por outra ferramenta) é detectada em cerca de 2 segundos por meio da notificação documentada do Registro — todas as interfaces mostram o que a máquina realmente executa, não o último clique.
- **Modo agente** — a suspensão por inatividade e a suspensão ao fechar a tampa ficam desativadas, enquanto a tela ainda pode ser desligada para economizar energia. O modo agente não substitui uma ação explícita do botão de energia. **Manter tela ligada** — a tela nunca se apaga. Ambas as opções são persistentes, são reaplicadas na inicialização, capturam o estado original do sistema antes da primeira escrita e o restauram ao serem desativadas — uma falha em qualquer ponto da sequência não pode confundir as próprias escritas do aplicativo com dados do usuário.
- **Desligar a tela agora** — o monitor se apaga instantaneamente enquanto tudo continua em execução; item de menu, botão do painel, chip do widget e atalho de teclado.
- **Ações do botão de energia e de fechamento da tampa** — toda a faixa documentada de ações, com ramificações independentes para alimentação externa e bateria, espelhando a granularidade das próprias opções de energia do Windows — além de **comportamentos personalizados de tampa que o Windows simplesmente não oferece**: alternar ciclicamente os modos de energia, mudar para um modo escolhido, executar um comando do usuário ou a ação nativa ausente de *desligar a tela*.
- **Automação de energia por aplicativo** (opt-in): regras como "game.exe em primeiro plano → Max" com um contrato deliberadamente estrito — somente transições, nunca volta a impor o modo entre as transições, qualquer escolha manual vence imediatamente, e o modo anterior é restaurado quando o aplicativo coberto pela regra sai do primeiro plano.
- **Sincronização da economia de energia** — Eco ativa a economia de energia do Windows 11, Max a desativa, Normal não a altera; aplicada uma única vez por alternância, nunca imposta contra o usuário.

**Análise forense de suspensão e bateria**

- **Medição do consumo em suspensão** em miliwatts-hora com um diário append-only, análise forense de fontes de ativação a partir do log de eventos do Power-Troubleshooter e estatísticas honestas que respeitam a quantização do firmware da bateria — uma sessão sem queda medida é relatada como *sem queda medida*, nunca como prova de consumo zero.
- **Diário de uso ativo da bateria** — sessões do momento em que o carregador é desligado até ser reconectado, com tempo total/ativo/em suspensão/não observado, contexto por minuto de watts, brilho, CPU, aplicativo em primeiro plano e modo de energia, e taxas ponderadas de descarga ativa. A atribuição de capacidade é deliberadamente conservadora: lacunas de cobertura e cadeias de minutos que cruzam suspensão são excluídas em vez de virarem medições falsas de watts por aplicativo ou modo.
- **Guardião de suspensão** — opcionalmente escalona uma suspensão longa e sem supervisão para hibernação: temporizadores de ativação de uso único armados ao entrar em suspensão, veto por presença do usuário, supressão de loop de ativação e restauração exata da política original de `RTCWAKE` quando o recurso é totalmente desativado.
- **Correções de um clique** — ativar hibernação, alternar a Inicialização rápida, `PlatformAoAcOverride` onde ele realmente se aplica — cada uma com detecção de capacidade, um consentimento interativo de UAC e rollback exato por configuração. Limites de hardware (consumo com a máquina totalmente desligada, carregamento somente a 12 V) são *explicados na interface* em vez de sugeridos como corrigíveis.

**Cuidado com o hardware do MiniBook X** — serviço opcional, estritamente protegido por consentimento explícito

- **Telemetria ao vivo da máquina** — porcentagem/saúde/desgaste/ciclos da bateria, watts de carga/descarga, carga/frequência/temperatura da CPU, potência do pacote, rpm e ciclo de trabalho do ventilador — no painel e na visão geral das configurações.
- **Limites de potência RAPL e controle da política do ventilador** por meio de um protocolo IPC versionado de lista branca para um serviço privilegiado que carrega apenas módulos PawnIO fixados por hash e com assinatura verificada. Baselines capturadas antes da escrita, verificação por releitura, recusa de escritas externas e restauração verificada ao estado de fábrica são impostos no código — consulte a [seção do serviço de hardware](#serviço-de-controle-de-hardware-arquitetura-da-rodada-9-implantação-endurecida-da-rodada-11) e [`docs/HW_VALIDATION_VERDICT.md`](docs/HW_VALIDATION_VERDICT.md) para saber exatamente o que "validado" cobre.
- **Central de drivers** — varredura de integridade dos dispositivos com explicações dos códigos de problema, avaliação de risco do driver gráfico e canais de download verificados (Microsoft Update Catalog com payloads verificados por SHA-256; o pacote de drivers de fábrica resolvido pelo portal do próprio fornecedor). Os downloads são verificados antes de qualquer decisão de instalação; instalar continua sendo uma etapa separada e explicitamente consentida.
- **Perfil experimental de tela de 60 Hz** — usa os timings de fábrica do painel e exige que o painel interno seja a única tela ativa. Um processo separado conduz o teste de 15 segundos e tenta restaurar 50 Hz ao expirar. Detalhes e limites honestos na [seção da tela](#perfil-de-taxa-de-atualização-da-tela-experimental-windows-chuwi-minibook-x).

**Qualidade no uso cotidiano**

- **Controles rápidos do sistema no painel** — controles de alternância de Wi-Fi/Bluetooth, controles deslizantes de brilho e volume; cada linha só aparece quando a capacidade realmente existe na máquina.
- **Atalhos de teclado globais** — registro da combinação por captura, detecção de conflitos tanto contra duplicatas internas quanto contra combinações pertencentes a outros aplicativos; cada atribuição começa vazia.
- **Interface em inglês e russo** com detecção automática da localidade do sistema.
- **Acessibilidade para leitores de tela desde a concepção** — o widget expõe toda a sua árvore de controles por meio do accesskit, e cada função do painel/configurações é duplicada no menu nativo da bandeja, que o próprio Windows renderiza de forma acessível.
- **Companheiro do ThrottleStop** — configura a instalação *do próprio usuário* do ThrottleStop para inicialização invisível. Nunca é baixado, nunca é empacotado, com uma elevação de UAC consentida a cada execução.
- **Ícones gerados proceduralmente** — não há recursos de imagem de terceiros em lugar nenhum.
- **Pequeno e silencioso** — um único executável, build de release otimizado para tamanho, CPU em ociosidade medida como zero e diagnósticos append-only que permanecem na casa de kilobytes.

Tudo acima está presente no build atual. Os mecanismos exatos, as evidências negativas e a cadeia de medição estão nas seções detalhadas abaixo e em `AGENT_LOG.md` — este projeto trata a palavra "testado" como uma afirmação que exige comprovação.

## Download e instalação (Windows)

As versões são distribuídas com um instalador [Inno Setup](https://jrsoftware.org/), por exemplo `minibook-toolkit-0.19.0-setup.exe`. Ele instala apenas para o usuário atual — sem direitos de administrador, sem aviso de UAC:

- arquivos em `%LOCALAPPDATA%\Programs\minibook-toolkit`,
- um atalho no Menu Iniciar em `Programs\MiniBook Toolkit`,
- registro padrão de desinstalação por usuário ("Aplicativos instalados" nas Configurações do Windows).

O instalador intencionalmente **não** cria uma entrada de inicialização automática: o MiniBook Toolkit gerencia a própria chave `Run` pela janela de configurações (ativada por padrão, com autorrecuperação), de modo que a decisão permanece no controle visível ao usuário, e não em uma etapa oculta do instalador.

**Aviso sobre o SmartScreen.** Os binários não são assinados com certificado de código (não há certificado — este é um projeto clean-room sem orçamento), portanto o Windows SmartScreen e alguns navegadores exibem um aviso no primeiro download/execução ("O Windows protegeu o computador" / "editor desconhecido"). Isso é esperado para software não assinado, não um sinal de adulteração: verifique o SHA-256 publicado com a release se quiser garantia, ou compile a partir do código-fonte — o build precisa apenas de rustup e dos binutils do MinGW, veja abaixo. A assinatura poderá ser reavaliada se o projeto um dia obtiver um certificado.

**Limite do Smart App Control.** Em sistemas em que o Windows Smart App Control está em modo de imposição, executáveis não assinados e ainda desconhecidos podem ser totalmente bloqueados, em vez de apenas gerar um aviso. Isso afeta o instalador e também scripts de build de Rust recém-compilados em uma máquina de desenvolvimento. Não há exceção suportada por aplicativo; até que o projeto obtenha assinatura confiável, esses sistemas podem recusar completamente a release. É uma limitação conhecida de distribuição — o instalador não tenta contornar a proteção.

Automação silenciosa é suportada com as opções padrão do Inno Setup (`/VERYSILENT /SUPPRESSMSGBOXES /NORESTART`). Se o MiniBook Toolkit estiver em execução quando você instalar, atualizar ou desinstalar, o instalador primeiro encerra à força exatamente os processos pertencentes à própria instalação — um fechamento normal é impossível porque o aplicativo redefine o fechamento da janela como retorno à bandeja, e o encerramento é seguro porque as escritas de arquivos do aplicativo são atômicas e gravadas com flush e as sequências interrompidas de configuração de energia são recuperáveis por meio dos backups persistentes. Uma segunda cópia do MiniBook Toolkit em outro local da máquina nunca é tocada. A desinstalação interativa pergunta se a configuração também deve ser removida; o padrão (Não) mantém `%APPDATA%\minibook-toolkit\config.toml`, incluindo os backups de recuperação de falhas das suas configurações originais de energia. Para ter um sistema totalmente restaurado antes de desinstalar, desative primeiro os recursos persistentes dentro do MiniBook Toolkit — defina ambos os limites do Guardião de suspensão como zero para que o backup de RTCWAKE seja restaurado, e remova o perfil de taxa de atualização da tela, se algum tiver sido instalado (a substituição de EDID fica no Registro e sobrevive à desinstalação); o desinstalador não pode executar essas etapas de convergência no nível do aplicativo depois de remover o programa.

## Atualização a partir do power-mode 0.10.x

O MiniBook Toolkit é o mesmo produto clean-room sob o nome da rodada 11, e o instalador deliberadamente mantém o AppId existente do Windows para que o Windows trate a mudança de marca como uma única cadeia de atualização/desinstalação, e não como dois aplicativos. Os novos arquivos são instalados em `%LOCALAPPDATA%\Programs\minibook-toolkit`; após uma instalação bem-sucedida, o instalador remove o executável herdado `%LOCALAPPDATA%\Programs\power-mode`, os arquivos do desinstalador e os atalhos do Menu Iniciar, deixando intactos os arquivos de usuário não relacionados.

A migração de dados é sem perdas e segura contra falhas, em vez de ser uma simples renomeação da única cópia do usuário. Na primeira execução, o aplicativo faz uma mesclagem de árvore de `%APPDATA%\power-mode` em `%APPDATA%\minibook-toolkit`:

- arquivos já existentes no destino sempre vencem — a migração nunca sobrescreve estado mais novo;
- diretórios são mesclados recursivamente, e arquivos de origem copiados só são removidos depois que os bytes de destino foram gravados com flush e verificados;
- os sobreviventes de colisões permanecem na árvore herdada em vez de serem destruídos silenciosamente;
- arquivos de estado mantêm nomes e bytes literalmente; a única renomeação intencional é `power-mode.log` → `minibook-toolkit.log`;
- o valor de inicialização automática `PowerMode` em HKCU torna-se `MiniBookToolkit` depois que o novo valor foi escrito;
- os três planos de energia do Windows são renomeados no lugar para `MiniBook Toolkit Eco/Normal/Max`, preservando seus GUIDs existentes, chaves de backup e todo o conteúdo das configurações de energia.

Um usuário migrado é uma atualização, não uma primeira execução: o assistente de primeira execução é suprimido automaticamente quando o estado herdado foi migrado.

O serviço opcional de hardware não pode ser migrado silenciosamente porque o controle de serviço corretamente exige elevação. Configurações → Hardware detecta um registro herdado órfão `power-mode-hw` e oferece um botão explícito de migração/reparo. A implantação interrompe e remove o registro herdado, migra o estado do serviço `%ProgramData%\power-mode` com as mesmas regras de mesclagem em árvore e instala o serviço endurecido da rodada 11. Seu executável no SCM é uma cópia preparada em `%ProgramData%\minibook-toolkit\bin\minibook-toolkit-hw.exe`, nunca a cópia gravável pelo usuário da instalação do aplicativo.

## Como os modos funcionam

### Windows

A alternância de modos não usa driver, serviço, acesso a MSR nem direitos de administrador. (Os caminhos separados e explicitamente iniciados pelo usuário para correção de suspensão e nova tentativa de diagnóstico podem solicitar um consentimento normal de UAC; a alternância comum de modos nunca o faz.) Na primeira inicialização, o aplicativo duplica de forma idempotente o plano de energia Equilibrado padrão do Windows três vezes:

- `MiniBook Toolkit Eco`
- `MiniBook Toolkit Normal`
- `MiniBook Toolkit Max`

`Normal` continua sendo um clone do Equilibrado e é um perfil de rollback/referência. Eco e Max são personalizados por meio de configurações documentadas do `powercfg`. Em particular, o Eco desativa o boost do processador (`PERFBOOSTMODE = 0`) e o Max ativa o boost agressivo (`PERFBOOSTMODE = 2`). Ambas as ramificações de configuração de CA e bateria são gravadas. Essas escritas no conteúdo dos planos só são executadas quando um plano está ausente ou seu GUID não corresponde ao GUID registrado na configuração do MiniBook Toolkit; a inicialização normal e a alternância normal de modos não reescrevem os planos.

O Windows tem dois controles de energia relacionados, mas distintos:

1. o plano de energia ativo clássico, e
2. a camada moderna **Modo de energia** do Windows 11, exibida em Configurações → Sistema → Energia e bateria.

A alternância de modos atualiza ambos. O plano clássico é ativado dentro do processo por meio de `PowerSetActiveScheme` da `powrprof.dll` (com um fallback oculto para `powercfg /setactive`), e a camada é gravada por meio de `PowerSetUserConfiguredACPowerMode` e `PowerSetUserConfiguredDCPowerMode`, de modo que o comportamento na rede elétrica e na bateria permaneça consistente:

|| MiniBook Toolkit | plano clássico | camada do Windows 11 |
|---|---|---|---|
|| Eco | `MiniBook Toolkit Eco` | Melhor eficiência de energia (`961cc777-2547-4f9d-8174-7d86181b8a7a`) |
|| Normal | `MiniBook Toolkit Normal` | Equilibrado (`00000000-0000-0000-0000-000000000000`) |
|| Max | `MiniBook Toolkit Max` | Melhor desempenho (`ded574b5-45a0-4f42-8737-46345c09c238`) |

Os pontos de entrada de `powrprof` são resolvidos em tempo de execução com `LoadLibraryA`/`GetProcAddress`; não são usados driver, serviço, acesso a MSR, elevação de administrador, dependência de `windows-sys` nem código da Microsoft empacotado. A execução da alternância é movida para um thread trabalhador de curta duração, de modo que a bandeja e o widget permaneçam responsivos enquanto o serviço de energia do Windows processa a chamada. Quaisquer subprocessos de console remanescentes (`powercfg`, shells de hooks) são iniciados com o sinalizador Win32 `CREATE_NO_WINDOW`, evitando que janelas de console pisquem a partir do processo da GUI.

As medições de verificação específicas da máquina estão em [`AGENT_LOG.md`](AGENT_LOG.md).

### Modo agente e manter tela ligada (Windows)

As duas opções são ortogonais aos três modos de energia e entre si. Ambas são armazenadas no arquivo de configuração e reaplicadas a cada inicialização do aplicativo.

**Modo agente** combina dois mecanismos:

1. `SetThreadExecutionState` com `ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_AWAYMODE_REQUIRED`, aplicado no thread de interface de longa duração do aplicativo. O estado de execução é um estado por thread, portanto aplicá-lo a partir de um dos threads trabalhadores de energia de curta duração perderia silenciosamente a asserção quando esse thread terminasse; a escolha de um thread com a vida útil do processo é deliberada. A asserção é dinâmica: o Windows a libera automaticamente quando o processo termina, mesmo em uma falha, portanto nada pode vazar. `ES_SYSTEM_REQUIRED` impede a suspensão por ociosidade. O Away mode (modo de ausência) tem semântica de melhor esforço para suspensão iniciada externamente (tela desligada, sistema continua em execução); ele não pode ser validado remotamente e está documentado como tal.
2. Escritas persistentes de `LIDACTION = 0` ("não fazer nada") no subgrupo de energia oculto `SUB_BUTTONS`, porque o fechamento da tampa é um botão de hardware que o estado de execução não consegue interceptar. Os valores são gravados para CA e bateria nos três planos `MiniBook Toolkit *` — de modo que o comportamento sobreviva às alternâncias de modo — além de um plano ativo externo, se algum estiver em uso. Antes da primeira escrita, os valores originais por plano são capturados na configuração (`windows.lid_backup` — desde a versão 2 do esquema de configuração, uma única tabela unificada compartilhada com os comportamentos personalizados de fechamento da tampa); desativar a opção os grava de volta e limpa o backup. Entradas de backup nunca são sobrescritas depois de capturadas, portanto uma falha em qualquer ponto da sequência não pode confundir os próprios zeros do aplicativo com dados do usuário; a convergência de inicialização conclui ou reaplica qualquer estado descrito pela configuração. As escritas passam pelo `powercfg` em threads trabalhadores com `CREATE_NO_WINDOW`, e o plano ativo é reaplicado depois para que a alteração tenha efeito imediato.

**Manter tela ligada** é puramente `SetThreadExecutionState` com `ES_DISPLAY_REQUIRED` adicionado (mais `ES_SYSTEM_REQUIRED`, porque uma máquina em suspensão não consegue manter a tela ligada). Nenhuma configuração persistente de energia é gravada e nada precisa ser restaurado.

**Desligar a tela agora** transmite `WM_SYSCOMMAND`/`SC_MONITORPOWER` com lparam 2 — o desligamento imediato documentado da tela — sem colocar o sistema em suspensão.

A máquina de validação é um sistema S3 clássico (`Standby (S3)`); `Standby (S0 Low Power Idle)` não é suportado por seu firmware, portanto nenhuma semântica de Modern Standby se aplica. A cadeia de validação comportamental (experimentos de tempo limite de ociosidade da tela com monitoramento de notificações de configuração de energia) está registrada em `AGENT_LOG.md`.

### Ação do botão de energia (Windows)

A janela de configurações gerencia o que o Windows faz quando o botão físico de energia é pressionado (`PBUTTONACTION` no subgrupo de energia oculto `SUB_BUTTONS`): **Padrão do sistema**, **Não fazer nada** (0), **Suspensão (Sleep)** (1), **Hibernação (Hibernate)** (2), **Desligar (Shut down)** (3) ou **Desligar a tela (Display off)** (4) — toda a faixa documentada de 0–4, verificada como gravável na máquina de validação. Os comportamentos quando conectado à energia e quando na bateria são configurados **independentemente por ramificação**, espelhando a granularidade das próprias opções de energia do Windows; a ação de cada ramificação é gravada nos três planos `MiniBook Toolkit *`, de modo que o comportamento sobreviva às alternâncias de modo, e o plano ativo é reaplicado para que a alteração tenha efeito imediato.

O espaço do usuário não consegue interceptar o próprio pressionamento do botão; o produto gerencia apenas a ação documentada do gerenciador de energia que o sucede. Comportamento por múltiplos cliques ou padrões de pressionamento é impossível no Windows, e um pressionamento longo continua sendo o desligamento forçado pelo firmware/EC, independentemente do que estiver configurado. Uma ação personalizada definida pelo aplicativo para o pressionamento do botão de energia foi projetada e avaliada experimentalmente na rodada 7 ("ação do sistema = desligar a tela, o aplicativo captura a transição de estado da tela e executa o comportamento personalizado em vez disso") e **não é implementável**: notificações `GUID_CONSOLE_DISPLAY_STATE` nunca foram entregues a janelas somente de mensagem nem a janelas de nível superior em seis variantes de experimento, mesmo enquanto o estado de energia da tela mudava visivelmente, e as consultas complementares de estado da tela via `NtPowerInformation` retornam `STATUS_INVALID_PARAMETER` no Windows 11 atual — a evidência negativa completa está em `AGENT_LOG.md`, e o código-fonte da sonda (`examples/displaystate_probe.rs`) é mantido no repositório como documentação do experimento.

`Padrão do sistema` não é um índice fixo embutido: é um estado de restauração/não gerenciado. Antes da primeira escrita gerenciada, os valores originais de CA/bateria por plano são capturados em `windows.power_button_backup` na configuração (nunca sobrescritos depois de capturados), e selecionar Padrão do sistema os grava de volta. O backup só é limpo depois de uma restauração bem-sucedida, e a convergência de inicialização conclui uma restauração interrompida — a mesma coreografia de segurança contra falhas do tratamento da tampa no modo agente. Planos cujos originais não podem ser lidos nunca são gravados.

### Ação de fechamento da tampa (Windows)

Duas camadas independentes, ambas configuradas na janela de configurações:

**Ação nativa da tampa** (`LIDACTION`, mesmo subgrupo oculto `SUB_BUTTONS`): Padrão do sistema, Não fazer nada (0), Suspensão (1), Hibernação (2) ou Desligar (3), novamente com ramificações independentes para alimentação externa e bateria gravadas nos três planos do MiniBook Toolkit. Deliberadamente, **não há uma entrada Desligar a tela**: o `powercfg` rejeita o índice 4 para a tampa como malformado no Windows 11 26H2 (medido) — use o comportamento personalizado abaixo para isso.

**Comportamento personalizado de fechamento da tampa** — coisas que o Windows simplesmente não consegue fazer, implementadas no espaço do usuário sobre a notificação documentada de configuração de energia `GUID_LIDSWITCH_STATE_CHANGE` (registro comprovado na inicialização; eventos físicos da tampa seguem a semântica documentada):

- **Não fazer nada** — no-op explícito para completude;
- **Alternar modos de energia ciclicamente** — cada fechamento da tampa percorre Eco → Normal → Max;
- **Mudar para um modo** — o fechamento da tampa sempre seleciona um modo configurado;
- **Executar um comando** — o fechamento da tampa executa um comando shell do usuário (`CREATE_NO_WINDOW`, como nos hooks);
- **Desligar a tela** — a ação nativa ausente, feita por meio do broadcast documentado `SC_MONITORPOWER`.

Qualquer comportamento personalizado ativo força a ação nativa da tampa para Não fazer nada em todos os planos gerenciados, de modo que os dois nunca se acumulem; os originais são capturados primeiro na tabela unificada `windows.lid_backup` e restaurados quando o recurso deixa de ser gerenciado — a mesma tabela de backup que o modo agente compartilha, portanto ambas as proteções coexistem e são restauradas corretamente. Comportamentos personalizados só funcionam enquanto o próprio MiniBook Toolkit está em execução (são recursos no espaço do usuário, apresentados honestamente como tal no texto das configurações).

### Guardião de suspensão/bateria (Windows)

A rodada 8 adiciona um recurso de análise de consumo em suspensão baseado em detecção. Ele sonda as capacidades da plataforma (`powercfg /a`, estado da hibernação, Inicialização rápida, presença de bateria e as configurações de energia relevantes) e nunca embute uma revisão ou modelo específico de MiniBook. O mesmo código distingue máquinas S3 clássicas de máquinas S0 Low Power Idle/Modern Standby; linhas de correção só são exibidas quando seus requisitos realmente se aplicam.

**Medição de consumo.** Uma janela oculta de nível superior que recebe broadcasts de energia registra sincronicamente os pontos de suspensão/retomada em JSON Lines append-only em `sleep-journal.jsonl` no diretório de configuração. A entrada de suspensão é gravada com flush antes que a máquina possa entrar em suspensão. Os pontos de bateria usam a capacidade de bateria do kernel em mWh, e não a porcentagem inteira. O EventID 1 do provedor Power-Troubleshooter é importado como histórico forense porque um único evento contém ambos os pontos extremos além da origem responsável pela ativação; linhas/eventos malformados são contados e isolados em vez de inferidos por suposição. O consumo em janela móvel é ponderado por duração/energia, sessões alimentadas por CA e sessões com ganho de carga são excluídas das médias de consumo em bateria, sessões classificadas como hibernação são excluídas das estatísticas de consumo em S3, e `NoMeasuredDrop` nunca é apresentado como prova de consumo zero porque o registrador de capacidade é quantizado.

**Escalonamento.** `hibernate_after_sleep_minutes_ac` e `hibernate_after_sleep_minutes_dc` são configuráveis independentemente; zero significa nunca. Os padrões são 0 em CA e 120 minutos em bateria. Quando o MiniBook Toolkit está em execução e observa `PBT_APMSUSPEND`, ele arma sincronicamente um temporizador de ativação de uso único local ao processo para o prazo configurado e depois grava a entrada durável no diário. Após a retomada, aguarda uma curta janela de tolerância, correlaciona o evento do Power-Troubleshooter, usa evidência direta do thread de espera quando disponível e hiberna somente quando o prazo decorreu sem supervisão. Qualquer broadcast de retomada pelo usuário ou entrada de teclado/mouse próxima à retomada ou depois dela cancela o escalonamento. Uma ativação a partir da hibernação sem entrada do usuário é novamente hibernada como `preserve_hibernate_intent`, porque o modo de usuário não consegue saber se S3 ou S4 será usado quando o temporizador é armado; a própria hibernação do guardião suprime o rearmamento uma vez, impedindo o loop suspensão→ativação→hibernação→ativação. Cada decisão é registrada no diário com chaves estáveis de ação/motivo legíveis por máquina.

O Windows só permite temporizadores de ativação de processos conforme a configuração `RTCWAKE` do plano ativo (`0` desativado, `1` ativado, `2` somente temporizadores importantes; temporizadores comuns de aplicativos precisam de `1`). Quando o guardião está ativado, o MiniBook Toolkit primeiro captura os valores originais de CA/bateria por plano, grava os valores necessários e executa a convergência de sequências interrompidas por falhas na inicialização. Quando ele está totalmente desativado (ambos os limites em zero), o backup é restaurado e só é limpo depois do sucesso; backups nunca são sobrescritos por estado mais novo pertencente ao MiniBook Toolkit.

**Limite de trabalho ativo.** Não existe API documentada do Windows que, sem elevação, enumere as solicitações de disponibilidade de energia de outros aplicativos. `powercfg /requests` exigiu privilégios de administrador na máquina de validação, e analisar seu texto localizado seria frágil; as alternativas nativas não documentadas são inadequadas para uma decisão crítica de segurança no nível do usuário. O guardião, portanto, usa deliberadamente a presença do usuário como seu único veto automático, em vez de fingir saber se um download ou trabalho em segundo plano é importante. A hibernação preserva a sessão dos aplicativos, mas transferências de rede e computações não continuam enquanto a máquina está hibernada; usuários que precisam de tarefas sem supervisão devem manter o limite correspondente em zero. Esse trade-off é explícito, em vez de escondido atrás de um detector falso de atividade.

**Análise forense e relatórios.** O painel desdobrável resume o consumo médio, o estado do guardião/número de ativações e uma economia estimada explicitamente contrafactual; as configurações mostram sessões recentes mais o texto bruto de diagnóstico de `powercfg /lastwake`, `/waketimers` e `/devicequery wake_armed`, rotulado como saída do Windows. O botão de relatório detalhado primeiro tenta `powercfg /sleepstudy` e um rastreamento de cinco segundos de `powercfg /energy` sem elevação. O Sleep Study só deixa de ser tentado quando a sondagem de capacidade prova positivamente que S0 Low Power Idle não está disponível; um resultado inconclusivo da sondagem não é reclassificado como não suportado, portanto o relatório somente leitura ainda é tentado. Se a geração do relatório falhar, o MiniBook Toolkit pede consentimento por um aviso normal de UAC e tenta novamente por meio de uma operação auxiliar controlada no mesmo executável. Os caminhos de saída dos relatórios são fixos no diretório `reports` da configuração, em vez de controlados pelo chamador, os arquivos HTML gerados com sucesso são abertos no navegador padrão, e Sleep Study não suportado é relatado como não suportado, sem simulação.

**Correção de um clique.** A hibernação pode ser ativada se estiver desativada; a Inicialização rápida pode ser alternada em qualquer direção; `PlatformAoAcOverride=0` só é oferecido em máquinas com S0 Low Power Idle e sem S3 clássico. Cada correção que altera estado lê o estado original, persiste esse estado na configuração, solicita um consentimento interativo de UAC, executa uma operação controlada em uma cópia de curta duração do mesmo executável e lê o resultado de volta. O rollback restaura o estado original exato daquele controle de correção — incluindo a ausência original do valor de Registro AoAc — e nunca recaptura a própria escrita do MiniBook Toolkit como original do usuário. A disponibilidade da hibernação e o DWORD da Inicialização rápida são controles relacionados, mas registrados independentemente; rollback não é um instantâneo da máquina inteira de configurações dependentes não relacionadas. Quando a política de administrador documentada da Microsoft `Require use of fast startup` está ativada, a linha mostra essa imposição da política e não oferece uma escrita local inútil de desativação; um rollback existente ainda pode restaurar o DWORD local que estava em backup. Fora isso, o próprio MiniBook Toolkit permanece sem elevação.

**Limites de hardware.** O consumo da bateria enquanto a máquina está totalmente desligada e o comportamento de carregamento somente a 12 V são propriedades de hardware/plataforma. O MiniBook Toolkit pode medir e explicar honestamente essas propriedades; software não consegue repará-las, e a interface diz isso em vez de insinuar o contrário.

### Companheiro do ThrottleStop (Windows)

ThrottleStop é um utilitário freeware separado da TechPowerUp. Ele não é open-source, portanto este repositório MIT clean-room nunca o baixa, empacota, copia ou reimplementa. O que o MiniBook Toolkit oferece é a configuração de uma instalação que o usuário já possui: bandeja → Configurações → **Configure ThrottleStop for invisible start** define as opções "Start minimized" e "Minimize on close" no `ThrottleStop.ini` do próprio usuário, de modo que execuções posteriores não mostrem janela nem botão na barra de tarefas — apenas o ícone da bandeja — e fechar a janela a minimize em vez de encerrar.

Fatos e limites:

- As opções ficam no bit `0x80` ("Start minimized") e no bit `0x800` ("Minimize on close") das máscaras hexadecimais `Options1..Options4` em `ThrottleStop.ini`. Esse mapeamento foi validado somente contra o **ThrottleStop 9.7**, tanto estaticamente quanto comportamentalmente (a evidência de validação está em `AGENT_LOG.md`); as constantes estão parametrizadas em `src/throttlestop.rs` para que uma versão futura do ThrottleStop possa ser revalidada e ajustada.
- O ThrottleStop reescreve seu ini ao sair, portanto editar o arquivo enquanto ele está em execução não é confiável. O companheiro, por isso, executa um ciclo parar → aplicar patch → reiniciar e mantém uma cópia de backup, ao lado do arquivo, do ini anterior ao patch. Quando os bits já estão corretos, o arquivo não é reescrito (`changed=false`), mas a reinicialização ainda acontece para que o estado final seja uniforme.
- O ThrottleStop normalmente é executado **com elevação**. Um processo comum do MiniBook Toolkit não consegue pará-lo ou reiniciá-lo com confiabilidade, portanto a operação é delegada a uma cópia de curta duração do mesmo binário do MiniBook Toolkit iniciada com ShellExecute `runas` — um consentimento interativo de UAC por execução, sem bypass de UAC, sem serviço, sem manipulação de token. O próprio MiniBook Toolkit continua sem precisar de elevação para qualquer outra coisa.
- A detecção examina o layout de pacotes winget por usuário (`%LOCALAPPDATA%\Microsoft\WinGet\Packages\TechPowerUp.ThrottleStop_*`); outros locais de instalação podem ser definidos explicitamente com `windows.throttlestop_path` na configuração.
- Não redistribua `ThrottleStop.exe` nem seus arquivos de driver dentro deste repositório ou de seus artefatos de release.

### Sincronização da economia de energia (Windows)

O Windows 11 tem uma **economia de energia** do sistema (o bloco das Configurações rápidas, sucessor da economia de bateria) que é independente tanto do plano clássico quanto da camada de Modo de energia. O MiniBook Toolkit a sincroniza com os três modos: mudar para **Eco ativa a economia de energia**, mudar para **Max a desativa**, e **Normal não a gerencia de forma alguma**. A preferência é configurável por modo (`[modes.eco]`/`[modes.normal]`/`[modes.max]`, `es_preference = "on" | "off" | "none"`).

Semântica e limites, honestamente:

- A preferência é aplicada **exatamente uma vez por alternância de modo bem-sucedida**. Não há loop contínuo de imposição: uma alteração manual da economia de energia feita pelo usuário depois disso nunca é sobrescrita até a próxima alternância de modo. O MiniBook Toolkit não luta contra o usuário.
- Quando a política de grupo documentada da Microsoft "Enable Energy Saver to Always Be On" (`HKLM\Software\Policies\Microsoft\Power\EnergySaver`, `EnableEnergySaver`) está em vigor, a escrita é deliberadamente ignorada e o fato é registrado, porque escritas no nível do usuário não têm significado sob essa política.
- Cada aplicação da preferência é registrada com seu estado anterior lido de volta por três canais independentes, de modo que o log mostre o que o sistema realmente fez, e não o que a escrita esperava.

O caminho de escrita usa uma publicação de estado **não documentada** do Windows Notification Facility (`ntdll!RtlPublishWnfStateData` no nome de estado `0x41C6013DA3BC3075`, payload u32 LE 1 = ligado / 2 = desligado) — o mesmo mecanismo executado pelo bloco das Configurações rápidas do Windows e o mesmo fato de interoperabilidade do qual o aplicativo de produção G-Helper depende em campo. Nenhum código de terceiros foi copiado; o nome do estado e a codificação do payload são fatos de interoperabilidade do sistema. Como a API não é documentada, ela pode mudar em um build futuro do Windows; o modo de falha é benigno (um NTSTATUS diferente de zero registrado, todos os outros recursos intactos). Os canais de leitura e a análise de risco completa estão documentados em `src/energysaver.rs` e `AGENT_LOG.md`.

O Linux não tem uma superfície de economia de energia no nível do sistema; a preferência é analisada, mas inerte nele.

### Perfil de taxa de atualização da tela (experimental, Windows, CHUWI MiniBook X)

O painel do MiniBook X vem de fábrica com taxa de atualização de 50 Hz. Configurações → Tela oferece um perfil opcional de 60 Hz construído estritamente a partir dos **próprios timings de fábrica do painel** (1200×1920 dentro dos totais de 1272×2174, reajustados para 50 e 60 Hz) — timings de terceiros ou calculados nunca são oferecidos, depois que o painel desta máquina exibiu faixas visíveis em um modo calculado "exato" durante o desenvolvimento.

O procedimento é deliberadamente fechado:

1. **A elegibilidade é verificada ao vivo.** A página lê a topologia de vídeo ativa por meio da API documentada `QueryDisplayConfig` e exige o painel de fábrica do CHUWI MiniBook X (U300) como o **único** caminho ativo — os controles de instalação e teste ficam desativados enquanto uma segunda tela estiver espelhada ou estendida, e o caminho de recuperação Remover permanece disponível para que um usuário em um monitor externo sempre consiga voltar ao estado de fábrica.
2. **A instalação é uma ação explícita de dois cliques** por meio de uma cópia de curta duração do mesmo binário, com consentimento de UAC. Ela grava um único bloco `EDID_OVERRIDE` sob a instância de dispositivo do próprio painel, não prossegue se já existir qualquer override ali, reinicia o adaptador gráfico e depois verifica novamente os bytes gravados — revertendo o próprio override se a verificação falhar. Uma reinicialização do driver apaga momentaneamente **todas** as telas conectadas.
3. **Try 60 Hz** fecha o Toolkit após a confirmação. Mantenha apenas a tela interna ativa. Uma caixa de diálogo separada do Windows dá 15 segundos para você decidir. Se a imagem estiver instável, selecione **Revert to 50 Hz**. Sem resposta, o processo de proteção tenta restaurar 50 Hz. **This session only** não define preferência de inicialização, mas o Windows pode lembrar o modo. **After reboots too** pede ao Toolkit para restaurar 60 Hz ao iniciar; a restauração ao entrar na sessão exige inicialização automática. O Toolkit reabre automaticamente.
4. **Remove the Toolkit profile** verifica o layout do registro e os dois primeiros descritores de timing contra perfis conhecidos do Toolkit, e não todo o EDID. Ele remove um override reconhecido e solicita uma reinicialização do driver. Para voltar a 50 Hz, use primeiro **Return to stock 50 Hz**.

Limitações honestas: o override de EDID **persiste entre reinicializações e entre desinstalações** até ser removido em Configurações → Tela; remova-o antes de desinstalar se você quiser um sistema completamente no estado de fábrica. Modos de tela ficam no território de firmware/driver, e nenhum resultado é garantido — se o painel mostrar faixas ou estiver piscando em 60 Hz, volte para 50 Hz, remova o perfil e, se a imagem ainda parecer errada, faça um desligamento completo (Shift + Desligar depois de salvar o trabalho). Veja a lista de limitações para o restante.

### Linux

O backend chama `powerprofilesctl`:

- Eco → `power-saver`
- Normal → `balanced`
- Max → `performance`

A dependência de execução é `power-profiles-daemon` / `powerprofilesctl`.

## Tecnologias

- Rust, edição 2021
- `tray-icon` / `muda` para a bandeja multiplataforma
- `eframe` / `egui` com o renderizador `glow` para o widget flutuante
- `dirs` e `toml` para configuração conforme a plataforma
- `winreg` somente no Windows para a chave Run por usuário e acesso ao Registro de somente leitura/correção
- FFI Win32 `powrprof` vinculada em tempo de execução no Windows para ativação do plano e da camada; implementada com FFI de `std`/`core` e sem crate adicional

O perfil de release usa `opt-level = "z"`, LTO thin, uma unidade de codegen, `panic = "abort"` e remoção de símbolos. O tamanho é priorizado em relação à velocidade máxima de renderização da interface porque o aplicativo é orientado por eventos e computacionalmente trivial.

## Compilação

### Requisitos no Windows

O projeto tem como alvo `stable-x86_64-pc-windows-gnu` e **não precisa do Visual Studio**.
Ele precisa, no entanto, de um conjunto suficientemente completo de binutils do MinGW no `PATH`, e esse é
um requisito real, fácil de deixar passar:

1. Instale o rustup com a toolchain GNU:

   ```powershell
   rustup install stable-x86_64-pc-windows-gnu
   ```

2. **O diretório MinGW autocontido do rustup não é suficiente por si só.**
   Ele inclui `dlltool.exe`, `ld.exe` e `gcc`, mas **não inclui `as.exe`**. O `dlltool`
   invoca o assembler em tempo de execução ao gerar as bibliotecas de importação
   `windows_x86_64_gnu`, portanto a etapa de vinculação falha em uma máquina nova com um
   erro `dlltool ... CreateProcess`. Você precisa de uma instalação completa dos binutils —
   o pacote MSYS2 `mingw-w64-x86_64-binutils` é a fonte canônica.

   Instale o [MSYS2](https://www.msys2.org/) e execute
   `pacman -S mingw-w64-x86_64-binutils` (seu `C:\msys64\mingw64\bin` então
   contém tudo o que é necessário), **ou** use o script do repositório, que
   baixa exatamente os mesmos pacotes diretamente de `repo.msys2.org` sem uma
   instalação do MSYS2 e os extrai em `target\tools\`, ignorado pelo git:

   ```powershell
   powershell -ExecutionPolicy Bypass -File scripts\setup-windows-build.ps1
   ```

   O script usa apenas o `tar.exe` embutido do Windows (que lê os
   pacotes pacman compactados em zstd) e mantém um cache dos pacotes baixados, portanto
   executá-lo novamente é barato. É exatamente a configuração usada na máquina de
   desenvolvimento; as versões precisas dos pacotes e a análise de dependências de DLL
   em tempo de execução estão registradas em `AGENT_LOG.md`. O script também compila o
   pequeno shim de pré-processador passthrough (`scripts/rcpp-shim.rs`) de que o `windres`
   GNU precisa em uma máquina sem compilador C para que o recurso de versão do Windows
   (propriedades do arquivo → Detalhes) possa ser embutido; sem ele o build ainda
   é bem-sucedido, apenas sem os metadados de versão.

3. Compile com o cargo e os binutils no `PATH`:

   ```powershell
   $env:PATH = "$PWD\target\tools\rcpp-shim;" +
     "$env:USERPROFILE\.cargo\bin;" +
     "$PWD\target\tools\msys2-binutils\extracted\mingw64\bin;" +
     $env:PATH
   cargo build --release
   ```

   Com uma instalação completa do MSYS2, use `C:\msys64\mingw64\bin` em vez do
   caminho `target\tools\...`. Qualquer shell que já resolva `as.exe`/`dlltool.exe`
   não precisa de nada além de:

   ```powershell
   cargo build --release
   ```

O executável único é:

```text
target\release\minibook-toolkit.exe
```

### Verificação de compilação no Linux

```bash
rustup target add x86_64-unknown-linux-gnu
cargo check --target x86_64-unknown-linux-gnu
```

Builds nativos da GUI em Linux também podem exigir bibliotecas de desenvolvimento do sistema necessárias à pilha da plataforma. O crate seleciona o backend de bandeja KSNI em Rust puro, portanto bibliotecas de desenvolvimento GTK não são exigidas pelo próprio `tray-icon`.

## Execução

```powershell
.\target\release\minibook-toolkit.exe
```

O aplicativo é um processo de bandeja. Ele não exige terminal nem elevação de administrador.

## Testes e geração de recursos

```powershell
cargo test
cargo run --release --example generate_icons
```

O exemplo regenera os arquivos PNG em `assets/` a partir da mesma geometria vetorial usada em tempo de execução.

## Configuração

O caminho padrão da configuração segue a convenção de configuração da plataforma. No Windows, normalmente é:

```text
%APPDATA%\minibook-toolkit\config.toml
```

Exemplo:

```toml
schema_version = 8
autostart = true
show_widget = false
widget_always_on_top = false
widget_x = 120.0
widget_y = 80.0
agent_mode = false
keep_screen_on = false

# Limites de escalonamento do Guardião de suspensão/bateria em minutos. Zero significa nunca.
hibernate_after_sleep_minutes_ac = 0
hibernate_after_sleep_minutes_dc = 120

# Ações do botão de energia e de fechamento nativo da tampa por ramificação.
# Padrão do sistema significa não gerenciado: nada é escrito, e quaisquer
# originais em backup são restaurados.
power_button_action_ac = "system_default"
power_button_action_dc = "system_default"
lid_action_ac = "system_default"
lid_action_dc = "system_default"

# Comportamento personalizado de fechamento da tampa (espaço do usuário, funciona
# enquanto o MiniBook Toolkit está em execução):
# system_default / do_nothing / cycle_modes / switch_mode / run_command /
# display_off. lid_custom_mode é o slug de modo para switch_mode,
# lid_custom_command é o comando de shell para run_command.
lid_custom_action = "system_default"
lid_custom_mode = "normal"
lid_custom_command = ""

# Quais itens de dados ao vivo o painel e o widget renderizam. Todos os padrões são true.
# Linhas detalhadas de bateria/GPU/memória são exclusivas do painel; o widget compacto
# mantém seu resumo intencionalmente menor de bateria + CPU.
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

# Sincronização da economia de energia por modo. Os padrões são mostrados; "none" significa
# que o modo nunca altera a economia de energia do sistema.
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
# Caminho explícito opcional para ThrottleStop.exe quando ele não está instalado no
# layout de pacotes winget por usuário. Somente substituição de detecção; nunca empacotado.
# throttlestop_path = "C:\\Tools\\ThrottleStop\\ThrottleStop.exe"
# Preenchido automaticamente enquanto o modo agente ou um comportamento personalizado
# de tampa força LIDACTION a zero, ou uma ação nativa de tampa gerenciada está em vigor;
# valores originais de tampa CA/bateria por plano aguardando restauração. Normalmente ausente/vazio.
# [windows.lid_backup]
# 05923c5a-.... = [1, 1]
# Mesma ideia para a ação gerenciada do botão de energia.
# [windows.power_button_backup]
# 05923c5a-.... = [4, 1]
# E para as escritas persistentes de tempo limite de suspensão do modo agente.
# [windows.agent_sleep_backup]
# 05923c5a-.... = [900, 600]
# Valores originais RTCWAKE CA/bateria por plano enquanto o guardião de suspensão precisa
# de temporizadores de ativação comuns. Normalmente ausente/vazio.
# [windows.rtcwake_backup]
# 05923c5a-.... = [1, 0]
# Estado do perfil de taxa de atualização da tela, gerenciado por Configurações → Tela
# e normalmente ausente. boot_hz = 60 reaplica uma taxa confirmada somente na inicialização
# do Toolkit — o Windows também pode lembrar o último modo independentemente.
# [display_unlock]
# installed_family = "factory"
# confirmed_rates = [60]
# boot_hz = 0
# Originais exatos anteriores à escrita para correção de suspensão. Esses campos são
# gerenciados pelo protocolo da interface/auxiliar e normalmente estão ausentes. O par
# AoAc distingue "não existe backup" de "o valor do Registro originalmente não existia".
# remediation_hibernate_original_enabled = false
# remediation_fast_startup_original_enabled = true
# remediation_aoac_original_present = true
# remediation_aoac_original_value = 0

[hooks]
on_eco = "C:\\Tools\\quiet-profile.cmd"
on_normal = ""
on_max = "C:\\Tools\\cooling-profile.cmd high"
```

Hooks são comandos de shell opcionais controlados pelo usuário, executados após uma alternância de modo bem-sucedida. Eles são o ponto de extensão para ferramentas de OEM ou utilitários avançados. No Windows, o shell do hook é iniciado com `CREATE_NO_WINDOW`, portanto um hook não abre uma janela de console piscando. (O acesso a hardware no próprio MiniBook Toolkit existe somente por meio do serviço separado de hardware da rodada 9, explicitamente protegido por consentimento e descrito abaixo — nunca por hooks, nunca sem elevação, nunca silenciosamente.)

TOML inválido não é ignorado silenciosamente: ele é movido para `config.toml.bad` e os padrões são usados.

### Usando hooks com o ThrottleStop

O companheiro descrito acima cobre o caso comum — fazer uma instalação existente do ThrottleStop iniciar invisivelmente. A orquestração de processos dependente de modo continua disponível por hooks, se você quiser: instale o ThrottleStop você mesmo, mantenha sua configuração no próprio `ThrottleStop.ini` e deixe o MiniBook Toolkit iniciar ou parar essa instalação separada quando os modos mudarem.

Exemplo (adapte o caminho e escolha os modos você mesmo):

```toml
[hooks]
# Iniciar a instalação separada de ThrottleStop do usuário quando Eco é selecionado.
on_eco = "start \"\" \"C:\\Tools\\ThrottleStop\\ThrottleStop.exe\""

# Interromper essa instalação nos outros modos. `exit /b 0` torna um processo já ausente
# um no-op em vez de uma falha de hook.
on_normal = "taskkill /IM ThrottleStop.exe /F >nul 2>&1 & exit /b 0"
on_max = "taskkill /IM ThrottleStop.exe /F >nul 2>&1 & exit /b 0"
```

Observações:

- Isto é apenas um exemplo de orquestração de processos, não um perfil térmico ou de tensão recomendado.
- Hooks são executados sem elevação, como o próprio MiniBook Toolkit. Iniciar ou encerrar uma instância elevada do ThrottleStop a partir de um hook é limitado pelas permissões do Windows; o auxiliar elevado e consentido do companheiro existe precisamente por causa desse limite. Para elevação sem supervisão, use as instruções oficiais do Agendador de Tarefas fora do MiniBook Toolkit.

## Serviço de controle de hardware (arquitetura da rodada 9, implantação endurecida da rodada 11)

A rodada 9 adiciona uma camada opcional de controle de hardware, estritamente protegida por consentimento explícito, para o Chuwi MiniBook X (Intel U300). Ela existe como um serviço privilegiado separado do Windows, arquiteturalmente isolado do aplicativo de bandeja:

```
unprivileged tray UI  →  ACL'd named pipe (strict versioned whitelist protocol)
                      →  minibook-toolkit-hw service  →  signed PawnIO driver  →  EC / MSR
```

Propriedades de segurança e proteção, impostas no código em vez de apenas documentadas:

- **Nenhum acesso arbitrário a hardware atravessa o pipe.** O protocolo é uma lista branca fixa de operações versionadas com enquadramento estrito e limitado em comprimento; a DACL do pipe concede acesso total a SYSTEM/Administradores e leitura/gravação a usuários locais autenticados, com clientes remotos rejeitados. Entrada malformada fecha a conexão.
- **Somente módulos upstream de PawnIO fixados por hash e com assinatura verificada são carregados.** A verificação de assinatura imposta pelo driver foi testada negativamente ao vivo: um blob de módulo com um único bit invertido é rejeitado com `STATUS_INVALID_SIGNATURE (0xC000A000)`.
- **O bootstrap dos pré-requisitos é explícito, fixado e de um único consentimento.** Ao clicar em Deploy, primeiro são baixados no processo sem privilégios exatamente dois artefatos upstream fixados — o instalador do PawnIO 2.2.0 e o arquivo de módulos assinados 0.2.12 —, seus hashes SHA-256 são verificados e apenas `IntelMSR.bin`, `LpcACPIEC.bin` e o aviso upstream `COPYING` são extraídos. Em seguida, um único prompt UAC executa uma operação auxiliar fechada que trata o diretório de staging local do usuário como entrada hostil, revalida cada byte, instala o PawnIO somente se o serviço do driver estiver ausente, nunca atualiza/rebaixa/repara/remove uma instalação existente do PawnIO, grava cópias endurecidas dos módulos e implanta o serviço. O PawnIO é tratado como um driver de kernel compartilhado e também não é removido depois pelo MiniBook Toolkit. URLs e hashes exatos são constantes em `src/hwbootstrap.rs`; a conclusão é verificada independentemente pelo estado do SCM, identidade exata de serviço/protocolo, hashes finais dos módulos e um roundtrip de capacidades, em vez de confiar na saída do helper.
- **Limites de potência RAPL** (PL1/PL2/janela por modo, configuráveis pelo usuário) implementam captura única da baseline de fábrica antes de qualquer escrita, verificação por releitura de cada escrita, recusa de conflito por escrita externa (escritas são totalmente recusadas enquanto o ThrottleStop está em execução), restauração verificada ao estado de fábrica em redefinição/desligamento e reverificação após a retomada da suspensão. Evidência de baseline corrompida desativa escritas em vez de ser sobrescrita.
- **Controle do ventilador** (classes de política Auto/Quiet/Balanced/Performance — o ciclo de trabalho bruto não é representável em nenhum lugar acima do controlador) implementa a arquitetura completa de titularidade: um marcador durável de titularidade, criado com semântica create-new antes da primeira escrita de hardware, leitura-modificação-escrita de exatamente um bit de controle, escritas de ciclo de trabalho confinadas ao conjunto validado (zero ou 20–88, qualificado ao vivo na rodada 13), rampa limitada a passos de +2/−1 que nunca entram na faixa baixa nunca validada, override de emergência térmica dirigido pela temperatura independente do pacote via MSR (nunca apenas pelo byte do EC), escritas verificadas por releitura, detecção de escrita externa que libera em vez de lutar, liberação fail-closed em perda de sensor ou violação de invariante, liberação idempotente limitada com evidência de `release_pending`, reconciliação na inicialização de estado órfão e um fluxo de recuperação supervisionado, explicitamente confirmado pelo usuário, para titularidade externa. Transições de energia liberam antes da suspensão dentro do orçamento de tempo do evento de energia e reverificam após a retomada.
- **Defesa em profundidade abaixo do controlador:** o caminho de escrita do EC no lado do serviço coloca em lista branca exatamente dois registradores, não importa o que qualquer camada superior peça; o caminho de escrita de MSR coloca em lista branca exatamente um.
- **Endurecimento de implantação da rodada 11:** o Service Control Manager nunca executa a cópia dentro do diretório do aplicativo gravável pelo usuário. A implantação prepara a imagem de execução em `%ProgramData%\minibook-toolkit\bin\minibook-toolkit-hw.exe`, aponta o registro do serviço para lá, remove novamente a imagem de execução na remoção consentida do serviço e se recusa a implantar quando um registro herdado indeletável deixaria dois intermediários disputando o mesmo hardware.
- **A retroiluminação do teclado é um negativo honesto:** a investigação estabeleceu que o controle fica na memória interna do I2EC, validada apenas na plataforma irmã N150, que mesmo a observação somente leitura exige escritas de configuração do SuperIO, e que o módulo assinado de fábrica que permite essas escritas é amplo demais para produção. A capacidade relata `NotProbed` com a causa em vez de fingir suporte.

**Fallback offline/manual de artefatos.** O download é explícito, mas não precisa ser feito necessariamente pelo próprio aplicativo. Se o GitHub estiver inacessível na máquina, baixe os arquivos fixados exatos em outro lugar, verifique os hashes em `src/hwbootstrap.rs`, coloque-os como `PawnIO_setup.exe` e `release_0_2_12.zip` em `%TEMP%\minibook-toolkit-pawnio-bootstrap` e depois clique em Deploy. Arquivos de cache com hash correspondente são reutilizados; divergências são excluídas ou recusadas. Se o PawnIO já estiver instalado, o arquivo do instalador não é necessário.

**Limite de validação do 0.18.0.** O bootstrap de UAC único foi validado ao vivo como reparo/atualização em um U300 que já tinha PawnIO 2.x: o instalador fixado corretamente não foi executado, os hashes finais dos módulos coincidiram, o binário do serviço foi substituído pelo 0.18.0 e a verificação SCM/módulos/IPC passou. Uma primeira instalação em uma máquina totalmente sem PawnIO continua sendo a única ramificação não testada.

**Status de validação, honestamente:** o caminho privilegiado de hardware foi validado ao vivo no MiniBook X antes da mudança de marca; a matriz completa de evidências está em `docs/HW_VALIDATION_VERDICT.md`. A imposição de assinatura do PawnIO, telemetria MSR, escrita/releitura/restauração RAPL, recusa de conflito com ThrottleStop, leituras de EC, o ciclo de vida do serviço e os mecanismos de titularidade/rampa/liberação do ventilador passaram em validação controlada no hardware. O controle sustentado do ventilador é verdadeiramente **parcial/disputado pela plataforma**: quando o gerenciamento térmico do firmware se reimpôs durante a validação, o controlador corretamente se recusou a lutar, liberou a titularidade, verificou o controle automático e relatou o evento. A rodada 11 mudou a identidade e o caminho de implantação do serviço. A cadeia renomeada de instalação/atualização/desinstalação foi então validada empiricamente na máquina de produção (rodada 25, evidências em `AGENT_LOG.md`): instalação silenciosa nova, proteção por caminho exato de cópias externas, encerramento em atualização sobre execução com restauração bit a bit do payload e desinstalação silenciosa com limpeza completa passaram. Dois caminhos permanecem honestamente não validados: a migração do power-mode herdado (exige uma instalação preparada anterior à mudança de marca, que não existe mais na máquina de validação) e a UX interativa das páginas do assistente.

## Limitações e problemas conhecidos

- A detecção de modo no Windows fora dos três planos `MiniBook Toolkit *` é uma heurística de apresentação. Clicar em um modo sempre executa uma alternância explícita.
- Modo agente, manter tela ligada e desligamento imediato da tela estão implementados para Windows. No Linux, as opções são persistidas, mas atualmente não têm efeito; bloqueios de inibição do logind são a implementação futura natural.
- O caminho físico de fechamento da tampa não pode ser comprovado remotamente: fechar a tampa exige alguém junto à máquina. O que a rodada 7 comprova é toda a cadeia, exceto o pressionamento físico: registro bem-sucedido para `GUID_LIDSWITCH_STATE_CHANGE` na inicialização, testes unitários byte a byte do analisador de broadcast, ações nativas por ramificação e a resolução que força "não fazer nada" aplicada e lida de volta em todos os planos, além de ciclos completos de backup/restauração retornando cada plano — incluindo um externo não relacionado — ao seu estado original exato (evidência completa em `AGENT_LOG.md`). O comportamento de tampa de ponta a ponta em si segue a semântica documentada de `powercfg`/notificações de configuração de energia.
- `ES_AWAYMODE_REQUIRED` é fixado sem erro, mas seu efeito no mundo real (converter suspensão iniciada externamente em operação com a tela desligada) não pode ser validado sem deliberadamente colocar a máquina em suspensão, o que é irrecuperável em uma sessão remota.
- O botão físico de energia não pode ser pressionado em uma sessão remota de validação. O que está comprovado é a configuração `PBUTTONACTION` lida de volta externamente para cada valor suportado em cada plano do MiniBook Toolkit; o comportamento real do pressionamento segue a semântica documentada do Windows, e o pressionamento longo continua sendo desligamento forçado pelo firmware/EC independentemente da configuração.
- A ação do botão de energia, as ações de fechamento da tampa e o companheiro do ThrottleStop são recursos do Windows; seus itens de menu ficam desativados no Linux. No Linux, o botão de energia e a tampa pertencem ao systemd-logind (`HandlePowerKey`/`HandleLidSwitch` em `/etc/systemd/logind.conf`), que exige editar um arquivo de configuração do sistema como root — fora do escopo no nível do usuário deste utilitário, por projeto.
- A leitura de watts é a estimativa de carga/descarga do firmware da bateria, não um medidor ao vivo de potência do sistema. Medido na máquina da rodada 7 (Windows 11 26H2, Intel U300): em CA o valor é telemetria do controlador de carga atualizada em degraus somente quando o registrador de capacidade avança — a cada ~15–30 s durante o carregamento a 7+ W, a cada poucos minutos na região de redução final com bateria cheia — e não responde à carga da CPU em CA dentro de uma janela de estresse de 20 s. Uma leitura zero ou sem direção significa "firmware não está relatando" e oculta a exibição em vez de mostrar um zero enganoso. O caminho de descarga não pôde ser medido remotamente (a máquina estava conectada à alimentação CA sempre que estava sob observação); o tratamento de sinal segue a semântica documentada e é baseado em magnitude, de modo que qualquer convenção de firmware é renderizada corretamente. A própria interface de configurações traz uma forma resumida dessa ressalva ao lado do alternador.
- Uma ação personalizada de botão de energia definida pelo aplicativo não é implementável no Windows atual: o experimento da rodada 7 (documentado em `AGENT_LOG.md`, código-fonte da sonda mantido em `examples/displaystate_probe.rs`) mostrou que notificações `GUID_CONSOLE_DISPLAY_STATE` nunca são entregues mesmo quando o estado de energia da tela muda, portanto o mecanismo projetado de "capturar a transição de desligamento da tela" não tem fonte de eventos. Comportamento de botão de energia por múltiplos cliques ou padrões de pressionamento continua impossível, como antes.
- O mapeamento de bits do ini do companheiro do ThrottleStop é validado somente contra o ThrottleStop 9.7 e precisa ser revalidado antes do uso com outras versões. Ele exige um consentimento interativo de UAC por execução e não pode operar sem supervisão. A detecção automática cobre o layout de pacotes winget por usuário; outros locais de instalação precisam de `windows.throttlestop_path`.
- O Guardião de suspensão/bateria está implementado somente para Windows. Ele só pode armar um escalonamento para uma transição de suspensão que observa enquanto o MiniBook Toolkit está em execução; importar o log de eventos pode reconstruir o histórico, mas não pode armar um temporizador retroativamente. Temporizadores de ativação são mecanismos de plataforma de melhor esforço, exigem que a política `RTCWAKE` do plano permita temporizadores comuns e não são garantias precisas de tempo real.
- O único veto automático de preservação de trabalho do guardião é evidência de entrada/retomada do usuário. Como documentado acima, não existe uma consulta global de trabalho ativo que seja confiável, documentada e disponível sem elevação; downloads e computações não continuam durante a hibernação, portanto usuários de tarefas sem supervisão devem definir o limite relevante como zero.
- A precisão da medição de consumo é limitada pela quantização de capacidade e pela cadência de atualização do firmware da bateria. Uma sessão sem queda medida de capacidade é rotulada honestamente como sem queda medida, não como consumo zero de energia.
- Sleep Study é inerentemente um relatório de Modern Standby e espera-se que esteja indisponível ou vazio na configuração S3 clássica da máquina de validação. O relatório de energia é um rastreamento real e curto de diagnóstico do kernel, melhor executado enquanto a máquina está ociosa; pode exigir um consentimento de UAC, e abrir o HTML resultante depende da associação de navegador da máquina.
- Escritas de correção de suspensão são ações raras e explícitas, não imposição contínua. Cada uma exige consentimento interativo de UAC; a correção de AoAc também exige reinicialização para fazer efeito. O rollback restaura o estado anterior à escrita registrado, mas não pode desfazer uma reinicialização que o usuário já tenha feito.
- Consumo de bateria com a máquina totalmente desligada e carregamento somente a 12 V são limites de hardware/plataforma, não defeitos de software que o MiniBook Toolkit possa corrigir.
- A validação da rodada 8 é intencionalmente conservadora: analisadores, reconstrução do diário, decisões, mapeamento de backup e serialização do auxiliar têm testes de unidade, e experimentos controlados anteriores validaram a cadeia de evidências do escalonamento de suspensão para hibernação. Um teste controlado final, aprovado pelo usuário, do fluxo completo de correção/rollback dirigido pela interface ainda está pendente; isso está documentado em `AGENT_LOG.md` em vez de ser tratado silenciosamente como concluído.
- Controles de hardware exigem o perfil Windows U300 suportado. O teste ao vivo cobriu assunção de controle e liberação do ventilador, não controle sustentado garantido contra intervenção do firmware. Veja `docs/HW_VALIDATION_VERDICT.md`.
- O perfil de taxa de atualização da tela é exclusivo do Windows e restrito a um painel reconhecido de fábrica do CHUWI MiniBook X (U300). Seus dados de Registro `EDID_OVERRIDE` **persistem entre reinicializações e entre desinstalações** até serem removidos em Configurações → Tela — reinstalar o toolkit e usar Remover continua sendo o caminho de limpeza suportado. Modos de tela são território de firmware/driver: o toolkit verifica o que grava e oferece um teste protegido com fallback automático para 50 Hz, mas não há **nenhuma garantia de segurança de hardware** — artefatos visíveis significam parar o teste, voltar para 50 Hz e remover o perfil.
- Atualizar o aplicativo de bandeja não substitui a imagem preparada do serviço de hardware em `%ProgramData%`; atualizações e remoção do serviço são etapas separadas que exigem consentimento em Configurações → Hardware.
- Linux tem cobertura de compilação, mas nenhuma validação de hardware em tempo de execução neste workspace.
- O caminho de inicialização automática após novo login é criado e inspecionável, mas uma validação completa de reinicialização/novo login não fez parte do teste na máquina de desenvolvimento, salvo quando explicitamente observado em `AGENT_LOG.md`.
- O widget flutuante usa uma janela OpenGL (`glow`). Drivers OpenGL muito antigos ou defeituosos podem impedir sua abertura; a bandeja continua sendo a interface primária. Nesta combinação Windows/winit, o tamanho e a posição iniciais da janela solicitados pelo construtor de viewport são descartados na criação; o MiniBook Toolkit reaplica ambos após a inicialização, o que é verificado empiricamente, mas pode interagir com configurações incomuns de DPI em vários monitores.
- A sincronização da economia de energia grava por meio de uma publicação de estado WNF não documentada. É o mesmo mecanismo executado pelo bloco das Configurações rápidas e comprovado em campo pelo G-Helper, mas a Microsoft pode alterá-lo sem aviso; uma falha é registrada e nunca quebra a própria alternância de modos. O `SystemStatusFlag` documentado de `GetSystemPowerStatus` não reflete o engajamento moderno da economia de energia em alimentação CA (medido na máquina de validação), portanto o produto lê o override do Registro e o canal de estado efetivo do kernel.
- O efeito de economia de energia do Eco depende da própria configuração de economia de energia da máquina (peso do brilho etc.); o MiniBook Toolkit apenas alterna o estado do sistema, não define o que a economia de energia faz.
- A memória ociosa medida na máquina de validação Windows ficou no limite: 50,09 MiB de memória privada (82,8 MiB de working set), ligeiramente acima da meta estrita de 50 MiB do produto, embora a CPU ociosa tenha medido zero. Isso está documentado com transparência em `AGENT_LOG.md`.
- A acessibilidade é deliberadamente em camadas: o widget expõe toda a sua árvore de controles a leitores de tela por meio do accesskit (medido), enquanto o painel desdobrável e a janela de configurações são *viewports filhas* do egui, para as quais o eframe 0.38 não inicializa nenhum adaptador de acessibilidade (`init_accesskit` é executado apenas para a viewport raiz — verificado no código-fonte do framework). Cada função do painel e das configurações, portanto, é duplicada no menu nativo da bandeja, que o próprio Windows renderiza de forma acessível; usuários de leitores de tela não perdem funcionalidade, apenas a apresentação em janela personalizada.
- Os planos do MiniBook Toolkit são cópias personalizadas fiéis, não clones byte a byte dos planos de fábrica do Windows (o Equilibrado de fábrica, por exemplo, mantém um brilho diferente); uma alternância externa para um plano externo é mostrada honestamente como um estado personalizado.

## Plano futuro

- Validação em tempo de execução em uma ou mais distribuições Linux.
- Notificações nativas opcionais do Windows para alternâncias que falharem.
- Validação em tempo de execução da ramificação normal de escalonamento em S3 e do rollback de correção sob um teste controlado de energia aprovado pelo usuário.
- Mais idiomas na interface (a infraestrutura de localização é orientada por dados).

## Autor

Criado e mantido por [geladons](https://github.com/geladons) como um projeto comunitário clean-room licenciado sob MIT — desenvolvido iterativamente com agentes de IA e validado em um CHUWI MiniBook X (U300) real; o diário completo de medições está em [`AGENT_LOG.md`](AGENT_LOG.md).

## Licença

MIT. Veja [`LICENSE`](LICENSE).

