//! PS3 PRX import parsing (`sys_proc_prx_param` -> libstub records).
//!
//! PS3 `ET_EXEC` executables carry their firmware imports in a
//! `PT_PROC_PRX_PARAM` (`0x6000_0002`) program header. It points at a
//! `sys_proc_prx_param` header (magic `0x1b43_4cec`) whose libstub table lists
//! each imported library, the NIDs of its functions and the stub-address
//! slots. Each stub slot initially holds the address of its 0x20-byte
//! trampoline; the trampoline loads that address and branches to the code word
//! read at it (`lwz r0,0(r12); lwz r2,4(r12); mtctr r0; bctr`). The loader
//! replaces every slot with the address of a `{code, toc}` HLE descriptor
//! whose code word is an HLE trap PC.

use crate::elf::ProgramHeader;
use crate::ppc::{Memory, PAGE_SIZE};
use crate::{Error, Result};

/// PS3 process parameter segment (present on fixed executables).
pub const PT_PROC_PARAM: u32 = 0x6000_0001;
/// PS3 process PRX parameter segment (`sys_proc_prx_param`).
pub const PT_PROC_PRX_PARAM: u32 = 0x6000_0002;
pub const PROC_PRX_PARAM_MAGIC: u32 = 0x1b43_4cec;
pub const PROC_PARAM_MAGIC: u32 = 0x13bc_c5f6;
/// Minimum size of a `sys_proc_prx_param` libstub record.
pub const LIBSTUB_RECORD_SIZE: usize = 0x2c;
/// Base of the mapped descriptor table for HLE import stubs.
pub const HLE_DESCRIPTOR_BASE: u64 = 0x3f00_0000;
/// Base of the HLE trap PCs used as synthetic imported function code.
pub const HLE_CODE_BASE: u64 = 0x3f01_0000;
/// Maximum number of imports the fixed HLE descriptor/stub tables hold.
pub const HLE_MAX_IMPORTS: usize = 512;
/// `sys_fs` library name and export NIDs.
pub const SYS_FS: &str = "sys_fs";
pub const NID_CELL_FS_STAT: u32 = 0x7de6_dced;
pub const NID_CELL_FS_OPEN: u32 = 0x718b_f5f8;
pub const NID_CELL_FS_LSEEK: u32 = 0xa397_d042;
pub const NID_CELL_FS_READ: u32 = 0x4d5f_f8e2;
/// `sysPrxForUser` library name in the libstub table.
pub const SYS_PRX_FOR_USER: &str = "sysPrxForUser";
/// `sysPrxForUser` NID for `sys_initialize_tls`.
pub const NID_SYS_INITIALIZE_TLS: u32 = 0x7446_80a2;
pub const NID_SYS_LWMUTEX_CREATE: u32 = 0x2f85_c0ef;
pub const NID_SYS_LWMUTEX_DESTROY: u32 = 0xc347_6d0c;
pub const NID_SYS_LWMUTEX_LOCK: u32 = 0x1573_dc3f;
pub const NID_SYS_LWMUTEX_TRYLOCK: u32 = 0xaeb7_8725;
pub const NID_SYS_LWMUTEX_UNLOCK: u32 = 0x1bc2_00f4;
pub const NID_SYS_TIME_GET_SYSTEM_TIME: u32 = 0x8461_e528;
pub const NID_SYS_PPU_THREAD_GET_ID: u32 = 0x350d_454e;
pub const NID_SYS_PPU_THREAD_CREATE: u32 = 0x24a1_ea07;
pub const NID_SYS_PPU_THREAD_EXIT: u32 = 0xaff0_80a4;
pub const NID_SYS_PROCESS_ATEXITSPAWN: u32 = 0x2c84_7572;
pub const NID_SYS_PROCESS_AT_EXITSPAWN: u32 = 0x9632_8741;
/// `sys_net` library name and export NIDs.
pub const SYS_NET: &str = "sys_net";
pub const NID_SYS_NET_INITIALIZE_NETWORK_EX: u32 = 0x139a_9e9b;
/// `cellNetCtl` library name and export NIDs.
pub const CELL_NET_CTL: &str = "cellNetCtl";
pub const NID_CELL_NET_CTL_INIT: u32 = 0xbd5a_59fc;
pub const NID_CELL_NET_CTL_TERM: u32 = 0x105e_e2cb;
pub const NID_CELL_NET_CTL_GET_STATE: u32 = 0x8b3e_ba69;
/// `cellSysmodule` library name and export NIDs.
pub const CELL_SYSMODULE: &str = "cellSysmodule";
pub const NID_CELL_SYSMODULE_LOAD: u32 = 0x3226_7a31;
pub const NID_CELL_SYSMODULE_UNLOAD: u32 = 0x112a_5ee9;
pub const NID_CELL_SYSMODULE_IS_LOADED: u32 = 0x5a59_e258;
/// `cellSysutil` library name and export NIDs.
pub const CELL_SYSUTIL: &str = "cellSysutil";
pub const NID_CELL_SYSUTIL_REGISTER_CALLBACK: u32 = 0x9d98_afa0;
/// GTA IV `cellSysutil` import after GCM setup (`cellVideoOutGetState`).
pub const NID_CELL_SYSUTIL_VIDEO_OUT_GET_STATE: u32 = 0x8875_72d5;
/// GTA IV `cellSysutil` import after video output state
/// (`cellVideoOutGetResolution`).
pub const NID_CELL_SYSUTIL_VIDEO_OUT_GET_RESOLUTION: u32 = 0xe558_748d;
/// GTA IV `cellSysutil` import after video output resolution
/// (`cellVideoOutGetResolutionAvailability`).
pub const NID_CELL_SYSUTIL_VIDEO_OUT_GET_RESOLUTION_AVAILABILITY: u32 = 0xa322_db75;
/// GTA IV `cellSysutil` import after GCM setup (`cellVideoOutConfigure`).
pub const NID_CELL_SYSUTIL_VIDEO_OUT_CONFIGURE: u32 = 0x0bae_8772;
/// `cellGcmSys` library name and export NIDs.
pub const CELL_GCM_SYS: &str = "cellGcmSys";
/// RPCS3 `cellGcmInit2_xB70B4AD3` (an unnamed `cellGcmInit` variant; no common
/// export name is known).
pub const NID_CELL_GCM_INIT2_X_B70B4AD3: u32 = 0xb70b_4ad3;
/// GTA IV `cellGcmSys` import after init (`cellGcmMapEaIoAddress`).
pub const NID_CELL_GCM_MAP_EA_IO_ADDRESS: u32 = 0x6344_1cb4;
/// GTA IV `cellGcmSys` import after map (`cellGcmGetConfiguration`).
pub const NID_CELL_GCM_GET_CONFIGURATION: u32 = 0xe315_a0b2;
/// GTA IV `cellGcmSys` import after configuration
/// (`cellGcmGetControlRegister`).
pub const NID_CELL_GCM_GET_CONTROL_REGISTER: u32 = 0xa547_adde;
/// GTA IV `cellGcmSys` import after control register
/// (`cellGcmGetLabelAddress`).
pub const NID_CELL_GCM_GET_LABEL_ADDRESS: u32 = 0xf801_96c1;
/// GTA IV `cellGcmSys` import after label address (`cellGcmSetFlipMode`).
pub const NID_CELL_GCM_SET_FLIP_MODE: u32 = 0x4ae8_d215;
/// GTA IV `cellGcmSys` import after flip mode (`cellGcmSetDisplayBuffer`).
pub const NID_CELL_GCM_SET_DISPLAY_BUFFER: u32 = 0xa53d_12ae;
/// GTA IV `cellGcmSys` import after display buffer (`cellGcmAddressToOffset`).
pub const NID_CELL_GCM_ADDRESS_TO_OFFSET: u32 = 0x21ac_3697;
/// `cellSysutilAvconfExt` library name and export NIDs.
pub const CELL_SYSUTIL_AVCONF_EXT: &str = "cellSysutilAvconfExt";
pub const NID_CELL_VIDEO_OUT_SET_GAMMA: u32 = 0xc702_0f62;
/// `cellSpurs` library name and export NIDs.
pub const CELL_SPURS: &str = "cellSpurs";
pub const NID_CELL_SPURS_ATTRIBUTE_INITIALIZE: u32 = 0x9518_0230;
pub const NID_CELL_SPURS_ATTRIBUTE_SET_NAME_PREFIX: u32 = 0x0752_9113;
pub const NID_CELL_SPURS_ATTRIBUTE_SET_SPU_THREAD_GROUP_TYPE: u32 = 0xa839_a4d9;
pub const NID_CELL_SPURS_INITIALIZE_WITH_ATTRIBUTE: u32 = 0xaa62_69a8;
pub const NID_CELL_SPURS_CREATE_JOB_CHAIN_WITH_ATTRIBUTE: u32 = 0x303c_19cd;
pub const NID_CELL_SPURS_JOB_CHAIN_ATTRIBUTE_INITIALIZE: u32 = 0x3548_f483;
pub const NID_CELL_SPURS_JOB_CHAIN_ATTRIBUTE_SET_HALT_ON_ERROR: u32 = 0xbb68_d76e;
pub const NID_CELL_SPURS_CREATE_TASKSET: u32 = 0x52cc_6c82;
pub const NID_CELL_SPURS_EVENT_FLAG_INITIALIZE: u32 = 0x5ef9_6465;
pub const NID_CELL_SPURS_EVENT_FLAG_ATTACH_LV2_EVENT_QUEUE: u32 = 0x8763_0976;
pub const NID_CELL_SPURS_TASK_GET_READ_ONLY_AREA_PATTERN: u32 = 0x7cb3_3c2e;
pub const NID_CELL_SPURS_TASK_GET_CONTEXT_SAVE_AREA_SIZE: u32 = 0x9034_e538;
/// GTA IV `cellSpurs` import after `cellGcmAddressToOffset`
/// (`cellSpursJobGuardInitialize`).
pub const NID_CELL_SPURS_JOB_GUARD_INITIALIZE: u32 = 0x68aa_eba9;
/// GTA IV `cellSpurs` import after `cellSpursJobGuardInitialize`
/// (`cellSpursJobGuardReset`).
pub const NID_CELL_SPURS_JOB_GUARD_RESET: u32 = 0x00af_2519;
/// Next GTA IV `cellSpurs` import after `cellSpursJobGuardReset`
/// (`cellSpursRunJobChain`, named only; no handler).
pub const NID_CELL_SPURS_RUN_JOB_CHAIN: u32 = 0xf317_31bb;
pub const NID_CELL_SPURS_TASK_GENERATE_LS_PATTERN: u32 = 0x9197_915f;
pub const NID_CELL_SPURS_CREATE_TASK: u32 = 0xbeb6_00ac;
pub const NID_CELL_SPURS_EVENT_FLAG_WAIT: u32 = 0x3735_23d4;
pub const NID_CELL_SPURS_EVENT_FLAG_TRY_WAIT: u32 = 0x6d2d_9339;
pub const NID_CELL_SPURS_EVENT_FLAG_SET: u32 = 0xf550_7729;
/// `cellSync` library name and export NIDs.
pub const CELL_SYNC: &str = "cellSync";
pub const NID_CELL_SYNC_MUTEX_INITIALIZE: u32 = 0xa907_2dee;
pub const NID_CELL_SYNC_MUTEX_LOCK: u32 = 0x1bb6_75c2;
pub const NID_CELL_SYNC_MUTEX_TRYLOCK: u32 = 0xd069_18c4;
pub const NID_CELL_SYNC_MUTEX_UNLOCK: u32 = 0x91f2_b7b0;
pub const NID_CELL_SYNC_BARRIER_INITIALIZE: u32 = 0x0725_4fda;
pub const NID_CELL_SYNC_BARRIER_NOTIFY: u32 = 0xf06a_6415;
pub const NID_CELL_SYNC_BARRIER_TRY_NOTIFY: u32 = 0x268e_dd6d;
pub const NID_CELL_SYNC_BARRIER_WAIT: u32 = 0x35f2_1355;
pub const NID_CELL_SYNC_BARRIER_TRY_WAIT: u32 = 0x6c27_2124;
pub const NID_CELL_SYNC_RWM_INITIALIZE: u32 = 0xfc48_b03f;
pub const NID_CELL_SYNC_RWM_READ: u32 = 0xcece_771f;
pub const NID_CELL_SYNC_RWM_TRY_READ: u32 = 0xa666_9751;
pub const NID_CELL_SYNC_RWM_WRITE: u32 = 0xed77_3f5f;
pub const NID_CELL_SYNC_RWM_TRY_WRITE: u32 = 0xba5b_ee48;
pub const NID_CELL_SYNC_QUEUE_INITIALIZE: u32 = 0x3929_948d;
pub const NID_CELL_SYNC_QUEUE_PUSH: u32 = 0x5ae8_41e5;
pub const NID_CELL_SYNC_QUEUE_TRY_PUSH: u32 = 0x7059_85cd;
pub const NID_CELL_SYNC_QUEUE_POP: u32 = 0x4da6_d7e0;
pub const NID_CELL_SYNC_QUEUE_TRY_POP: u32 = 0xa58d_f87f;
pub const NID_CELL_SYNC_QUEUE_PEEK: u32 = 0x4815_4c9b;
pub const NID_CELL_SYNC_QUEUE_TRY_PEEK: u32 = 0x68af_923c;
pub const NID_CELL_SYNC_QUEUE_SIZE: u32 = 0x4da3_49b2;
pub const NID_CELL_SYNC_QUEUE_CLEAR: u32 = 0xa536_2e73;
pub const NID_CELL_SYNC_LFQUEUE_INITIALIZE: u32 = 0xaa35_5278;
pub const NID_CELL_SYNC_LFQUEUE_CLEAR: u32 = 0x2af0_c515;
pub const NID_CELL_SYNC_LFQUEUE_SIZE: u32 = 0x167e_a63e;
pub const NID_CELL_SYNC_LFQUEUE_DEPTH: u32 = 0xe18c_273c;
pub const NID_CELL_SYNC_LFQUEUE_GET_DIRECTION: u32 = 0xd59a_a307;
pub const NID_CELL_SYNC_LFQUEUE_GET_ENTRY_SIZE: u32 = 0x0c7c_b9f7;
pub const NID_CELL_SYNC_LFQUEUE_GET_SIGNAL_ADDRESS: u32 = 0xaff7_627a;
pub const NID_CELL_SYNC_LFQUEUE_ATTACH_LV2_EVENT_QUEUE: u32 = 0x54fc_2032;
pub const NID_CELL_SYNC_LFQUEUE_DETACH_LV2_EVENT_QUEUE: u32 = 0x811d_148e;
pub const NID_CELL_SYNC_LFQUEUE_GET_PUSH_POINTER: u32 = 0xe9bf_2110;
pub const NID_CELL_SYNC_LFQUEUE_COMPLETE_PUSH_POINTER: u32 = 0x4e88_c68d;
pub const NID_CELL_SYNC_LFQUEUE_PUSH_BODY: u32 = 0xba59_61ca;
pub const NID_CELL_SYNC_LFQUEUE_GET_POP_POINTER: u32 = 0x74c3_7666;
pub const NID_CELL_SYNC_LFQUEUE_COMPLETE_POP_POINTER: u32 = 0xfe74_e8e7;
pub const NID_CELL_SYNC_LFQUEUE_POP_BODY: u32 = 0xe1bc_7add;
/// Hidden ANY2ANY LFQueue helper NIDs (implemented in `ppc.rs`).
pub const NID_CELL_SYNC_LFQUEUE_GET_PUSH_POINTER2: u32 = 0x6bb4_ef9d;
pub const NID_CELL_SYNC_LFQUEUE_COMPLETE_PUSH_POINTER2: u32 = 0x35bb_dad2;
pub const NID_CELL_SYNC_LFQUEUE_GET_POP_POINTER2: u32 = 0x4635_6fe0;
pub const NID_CELL_SYNC_LFQUEUE_COMPLETE_POP_POINTER2: u32 = 0x7a51_deee;

/// Known `sysPrxForUser` export names used in fail-loud import errors.
pub fn sysprx_nid_name(nid: u32) -> Option<&'static str> {
    match nid {
        NID_SYS_LWMUTEX_CREATE => Some("sys_lwmutex_create"),
        NID_SYS_LWMUTEX_DESTROY => Some("sys_lwmutex_destroy"),
        NID_SYS_LWMUTEX_LOCK => Some("sys_lwmutex_lock"),
        NID_SYS_LWMUTEX_TRYLOCK => Some("sys_lwmutex_trylock"),
        NID_SYS_LWMUTEX_UNLOCK => Some("sys_lwmutex_unlock"),
        NID_SYS_INITIALIZE_TLS => Some("sys_initialize_tls"),
        NID_SYS_PPU_THREAD_GET_ID => Some("sys_ppu_thread_get_id"),
        NID_SYS_TIME_GET_SYSTEM_TIME => Some("sys_time_get_system_time"),
        NID_SYS_PROCESS_ATEXITSPAWN => Some("_sys_process_atexitspawn"),
        NID_SYS_PROCESS_AT_EXITSPAWN => Some("_sys_process_at_Exitspawn"),
        NID_SYS_PPU_THREAD_CREATE => Some("sys_ppu_thread_create"),
        NID_SYS_PPU_THREAD_EXIT => Some("sys_ppu_thread_exit"),
        0xe6f2_c1e7 => Some("sys_process_exit"),
        0xe0da_8efd => Some("sys_spu_image_close"),
        0xa2c7_ba64 => Some("sys_process_exitspawn_with_level"),
        _ => None,
    }
}

/// Known export names for any HLE library, used in fail-loud import errors.
pub fn nid_name(library: &str, nid: u32) -> Option<&'static str> {
    match library {
        SYS_FS => match nid {
            NID_CELL_FS_STAT => Some("cellFsStat"),
            NID_CELL_FS_OPEN => Some("cellFsOpen"),
            NID_CELL_FS_LSEEK => Some("cellFsLseek"),
            NID_CELL_FS_READ => Some("cellFsRead"),
            _ => None,
        },
        SYS_PRX_FOR_USER => sysprx_nid_name(nid),
        SYS_NET => match nid {
            NID_SYS_NET_INITIALIZE_NETWORK_EX => Some("sys_net_initialize_network_ex"),
            _ => None,
        },
        CELL_NET_CTL => match nid {
            NID_CELL_NET_CTL_INIT => Some("cellNetCtlInit"),
            NID_CELL_NET_CTL_TERM => Some("cellNetCtlTerm"),
            NID_CELL_NET_CTL_GET_STATE => Some("cellNetCtlGetState"),
            _ => None,
        },
        CELL_SYSMODULE => match nid {
            NID_CELL_SYSMODULE_LOAD => Some("cellSysmoduleLoadModule"),
            NID_CELL_SYSMODULE_UNLOAD => Some("cellSysmoduleUnloadModule"),
            NID_CELL_SYSMODULE_IS_LOADED => Some("cellSysmoduleIsLoaded"),
            _ => None,
        },
        CELL_SYSUTIL => match nid {
            NID_CELL_SYSUTIL_REGISTER_CALLBACK => Some("cellSysutilRegisterCallback"),
            NID_CELL_SYSUTIL_VIDEO_OUT_GET_STATE => Some("cellVideoOutGetState"),
            NID_CELL_SYSUTIL_VIDEO_OUT_GET_RESOLUTION => Some("cellVideoOutGetResolution"),
            NID_CELL_SYSUTIL_VIDEO_OUT_GET_RESOLUTION_AVAILABILITY => {
                Some("cellVideoOutGetResolutionAvailability")
            }
            NID_CELL_SYSUTIL_VIDEO_OUT_CONFIGURE => Some("cellVideoOutConfigure"),
            _ => None,
        },
        CELL_SYSUTIL_AVCONF_EXT => match nid {
            NID_CELL_VIDEO_OUT_SET_GAMMA => Some("cellVideoOutSetGamma"),
            _ => None,
        },
        CELL_GCM_SYS => match nid {
            NID_CELL_GCM_INIT2_X_B70B4AD3 => Some("cellGcmInit2_xB70B4AD3"),
            NID_CELL_GCM_MAP_EA_IO_ADDRESS => Some("cellGcmMapEaIoAddress"),
            NID_CELL_GCM_GET_CONFIGURATION => Some("cellGcmGetConfiguration"),
            NID_CELL_GCM_GET_CONTROL_REGISTER => Some("cellGcmGetControlRegister"),
            NID_CELL_GCM_GET_LABEL_ADDRESS => Some("cellGcmGetLabelAddress"),
            NID_CELL_GCM_SET_FLIP_MODE => Some("cellGcmSetFlipMode"),
            NID_CELL_GCM_SET_DISPLAY_BUFFER => Some("cellGcmSetDisplayBuffer"),
            NID_CELL_GCM_ADDRESS_TO_OFFSET => Some("cellGcmAddressToOffset"),
            _ => None,
        },
        CELL_SPURS => match nid {
            NID_CELL_SPURS_JOB_GUARD_RESET => Some("cellSpursJobGuardReset"),
            0x039d_70b7 => Some("cellSpursQueueDetachLv2EventQueue"),
            NID_CELL_SPURS_ATTRIBUTE_SET_NAME_PREFIX => Some("cellSpursAttributeSetNamePrefix"),
            0x082b_fb09 => Some("_cellSpursQueueInitialize"),
            0x22aa_b31d => Some("cellSpursEventFlagDetachLv2EventQueue"),
            NID_CELL_SPURS_CREATE_JOB_CHAIN_WITH_ATTRIBUTE => {
                Some("cellSpursCreateJobChainWithAttribute")
            }
            NID_CELL_SPURS_JOB_CHAIN_ATTRIBUTE_INITIALIZE => {
                Some("_cellSpursJobChainAttributeInitialize")
            }
            NID_CELL_SPURS_EVENT_FLAG_WAIT => Some("cellSpursEventFlagWait"),
            0x4e66_d483 => Some("cellSpursDetachLv2EventQueue"),
            NID_CELL_SPURS_CREATE_TASKSET => Some("cellSpursCreateTaskset"),
            NID_CELL_SPURS_EVENT_FLAG_INITIALIZE => Some("_cellSpursEventFlagInitialize"),
            NID_CELL_SPURS_EVENT_FLAG_ATTACH_LV2_EVENT_QUEUE => {
                Some("cellSpursEventFlagAttachLv2EventQueue")
            }
            NID_CELL_SPURS_JOB_GUARD_INITIALIZE => Some("cellSpursJobGuardInitialize"),
            NID_CELL_SPURS_EVENT_FLAG_TRY_WAIT => Some("cellSpursEventFlagTryWait"),
            0x738e_40e6 => Some("cellSpursShutdownJobChain"),
            NID_CELL_SPURS_TASK_GET_READ_ONLY_AREA_PATTERN => {
                Some("cellSpursTaskGetReadOnlyAreaPattern")
            }
            NID_CELL_SPURS_TASK_GET_CONTEXT_SAVE_AREA_SIZE => {
                Some("cellSpursTaskGetContextSaveAreaSize")
            }
            0x9106_6667 => Some("cellSpursQueuePopBody"),
            NID_CELL_SPURS_TASK_GENERATE_LS_PATTERN => Some("cellSpursTaskGenerateLsPattern"),
            NID_CELL_SPURS_ATTRIBUTE_INITIALIZE => Some("_cellSpursAttributeInitialize"),
            0x9f72_add3 => Some("cellSpursJoinTaskset"),
            0xa789_e631 => Some("cellSpursShutdownTaskset"),
            0xa7c0_66de => Some("cellSpursJoinJobChain"),
            NID_CELL_SPURS_ATTRIBUTE_SET_SPU_THREAD_GROUP_TYPE => {
                Some("cellSpursAttributeSetSpuThreadGroupType")
            }
            NID_CELL_SPURS_INITIALIZE_WITH_ATTRIBUTE => Some("cellSpursInitializeWithAttribute"),
            0xb9bc_6207 => Some("cellSpursAttachLv2EventQueue"),
            NID_CELL_SPURS_JOB_CHAIN_ATTRIBUTE_SET_HALT_ON_ERROR => {
                Some("cellSpursJobChainAttributeSetHaltOnError")
            }
            NID_CELL_SPURS_CREATE_TASK => Some("cellSpursCreateTask"),
            0xca4c_4600 => Some("cellSpursFinalize"),
            0xd5d0_b256 => Some("cellSpursJobGuardNotify"),
            0xe0a6_dbe4 => Some("_cellSpursSendSignal"),
            0xe544_3be7 => Some("cellSpursQueueAttachLv2EventQueue"),
            NID_CELL_SPURS_RUN_JOB_CHAIN => Some("cellSpursRunJobChain"),
            NID_CELL_SPURS_EVENT_FLAG_SET => Some("cellSpursEventFlagSet"),
            _ => None,
        },
        CELL_SYNC => match nid {
            NID_CELL_SYNC_BARRIER_INITIALIZE => Some("cellSyncBarrierInitialize"),
            NID_CELL_SYNC_LFQUEUE_GET_ENTRY_SIZE => Some("cellSyncLFQueueGetEntrySize"),
            NID_CELL_SYNC_LFQUEUE_SIZE => Some("cellSyncLFQueueSize"),
            NID_CELL_SYNC_MUTEX_LOCK => Some("cellSyncMutexLock"),
            NID_CELL_SYNC_BARRIER_TRY_NOTIFY => Some("cellSyncBarrierTryNotify"),
            NID_CELL_SYNC_LFQUEUE_CLEAR => Some("cellSyncLFQueueClear"),
            NID_CELL_SYNC_BARRIER_WAIT => Some("cellSyncBarrierWait"),
            NID_CELL_SYNC_QUEUE_INITIALIZE => Some("cellSyncQueueInitialize"),
            NID_CELL_SYNC_QUEUE_PEEK => Some("cellSyncQueuePeek"),
            NID_CELL_SYNC_QUEUE_SIZE => Some("cellSyncQueueSize"),
            NID_CELL_SYNC_QUEUE_POP => Some("cellSyncQueuePop"),
            NID_CELL_SYNC_LFQUEUE_COMPLETE_PUSH_POINTER => {
                Some("_cellSyncLFQueueCompletePushPointer")
            }
            NID_CELL_SYNC_LFQUEUE_ATTACH_LV2_EVENT_QUEUE => {
                Some("_cellSyncLFQueueAttachLv2EventQueue")
            }
            NID_CELL_SYNC_QUEUE_PUSH => Some("cellSyncQueuePush"),
            NID_CELL_SYNC_QUEUE_TRY_PEEK => Some("cellSyncQueueTryPeek"),
            NID_CELL_SYNC_BARRIER_TRY_WAIT => Some("cellSyncBarrierTryWait"),
            NID_CELL_SYNC_QUEUE_TRY_PUSH => Some("cellSyncQueueTryPush"),
            NID_CELL_SYNC_LFQUEUE_GET_POP_POINTER => Some("_cellSyncLFQueueGetPopPointer"),
            NID_CELL_SYNC_LFQUEUE_DETACH_LV2_EVENT_QUEUE => {
                Some("_cellSyncLFQueueDetachLv2EventQueue")
            }
            NID_CELL_SYNC_MUTEX_UNLOCK => Some("cellSyncMutexUnlock"),
            NID_CELL_SYNC_QUEUE_CLEAR => Some("cellSyncQueueClear"),
            NID_CELL_SYNC_QUEUE_TRY_POP => Some("cellSyncQueueTryPop"),
            NID_CELL_SYNC_RWM_TRY_READ => Some("cellSyncRwmTryRead"),
            NID_CELL_SYNC_MUTEX_INITIALIZE => Some("cellSyncMutexInitialize"),
            NID_CELL_SYNC_LFQUEUE_INITIALIZE => Some("cellSyncLFQueueInitialize"),
            NID_CELL_SYNC_LFQUEUE_GET_SIGNAL_ADDRESS => {
                Some("_cellSyncLFQueueGetSignalAddress")
            }
            NID_CELL_SYNC_LFQUEUE_PUSH_BODY => Some("_cellSyncLFQueuePushBody"),
            NID_CELL_SYNC_RWM_TRY_WRITE => Some("cellSyncRwmTryWrite"),
            NID_CELL_SYNC_RWM_READ => Some("cellSyncRwmRead"),
            NID_CELL_SYNC_MUTEX_TRYLOCK => Some("cellSyncMutexTryLock"),
            NID_CELL_SYNC_LFQUEUE_GET_DIRECTION => Some("cellSyncLFQueueGetDirection"),
            NID_CELL_SYNC_LFQUEUE_DEPTH => Some("cellSyncLFQueueDepth"),
            NID_CELL_SYNC_LFQUEUE_POP_BODY => Some("_cellSyncLFQueuePopBody"),
            NID_CELL_SYNC_LFQUEUE_GET_PUSH_POINTER => {
                Some("_cellSyncLFQueueGetPushPointer")
            }
            NID_CELL_SYNC_RWM_WRITE => Some("cellSyncRwmWrite"),
            NID_CELL_SYNC_BARRIER_NOTIFY => Some("cellSyncBarrierNotify"),
            NID_CELL_SYNC_RWM_INITIALIZE => Some("cellSyncRwmInitialize"),
            NID_CELL_SYNC_LFQUEUE_COMPLETE_POP_POINTER => {
                Some("_cellSyncLFQueueCompletePopPointer")
            }
            NID_CELL_SYNC_LFQUEUE_GET_PUSH_POINTER2 => Some("_cellSyncLFQueueGetPushPointer2"),
            NID_CELL_SYNC_LFQUEUE_COMPLETE_PUSH_POINTER2 => {
                Some("_cellSyncLFQueueCompletePushPointer2")
            }
            NID_CELL_SYNC_LFQUEUE_GET_POP_POINTER2 => Some("_cellSyncLFQueueGetPopPointer2"),
            NID_CELL_SYNC_LFQUEUE_COMPLETE_POP_POINTER2 => {
                Some("_cellSyncLFQueueCompletePopPointer2")
            }
            _ => None,
        },
        _ => None,
    }
}

/// One imported PRX function: where its stub lives, the slot the stub loads
/// and its library and NID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrxImport {
    pub library: String,
    pub nid: u32,
    /// Address of the 0x20-byte import trampoline.
    pub stub: u64,
    /// Address of the 32-bit slot loaded by the trampoline.
    pub slot: u64,
}

/// One resolved HLE import installed in [`crate::ppc::Ppc64`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HleImport {
    pub library: String,
    pub nid: u32,
    pub stub: u64,
    /// Synthetic PC in the HLE trap range that dispatches this import.
    pub code: u64,
}

fn read_mapped(memory: &Memory, addr: u64, len: usize, what: &str) -> Result<Vec<u8>> {
    memory.read_bytes(addr, len).map_err(|_| {
        Error::Format(format!(
            "{what} at {addr:#x} ({len:#x} bytes) is not mapped"
        ))
    })
}

fn read_u32_mapped(memory: &Memory, addr: u64, what: &str) -> Result<u32> {
    let b = read_mapped(memory, addr, 4, what)?;
    Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

fn read_cstr(memory: &Memory, addr: u64, what: &str) -> Result<String> {
    if addr == 0 {
        return Err(Error::Format(format!("{what}: null string pointer")));
    }
    let mut bytes = Vec::new();
    for i in 0..64u64 {
        let b = memory.read_u8(addr + i).map_err(|_| {
            Error::Format(format!("{what} at {addr:#x} is not mapped"))
        })?;
        if b == 0 {
            return String::from_utf8(bytes).map_err(|_| {
                Error::Format(format!("{what} at {addr:#x} is not valid UTF-8"))
            });
        }
        bytes.push(b);
    }
    Err(Error::Format(format!(
        "{what} at {addr:#x} is not NUL-terminated within 64 bytes"
    )))
}

/// Parse the import list from a loaded PS3 `ET_EXEC` image.
///
/// Returns an empty list when there is no `PT_PROC_PRX_PARAM` segment.
/// Malformed headers, libstub records, names or stub slots fail loudly.
pub fn parse_imports(memory: &Memory, phdrs: &[ProgramHeader]) -> Result<Vec<PrxImport>> {
    let Some(ph) = phdrs
        .iter()
        .find(|ph| ph.p_type == PT_PROC_PRX_PARAM && ph.p_filesz > 0)
    else {
        return Ok(Vec::new());
    };
    if ph.p_filesz < 0x20 {
        return Err(Error::Format(format!(
            "PT_PROC_PRX_PARAM at {:#x}: p_filesz {:#x} is smaller than 0x20",
            ph.p_vaddr, ph.p_filesz
        )));
    }
    if ph.p_vaddr % 4 != 0 {
        return Err(Error::Format(format!(
            "PT_PROC_PRX_PARAM at {:#x}: p_vaddr is not 4-byte aligned",
            ph.p_vaddr
        )));
    }
    let header = read_mapped(
        memory,
        ph.p_vaddr,
        0x20,
        "sys_proc_prx_param header (PT_PROC_PRX_PARAM)",
    )?;
    let magic = u32::from_be_bytes(header[4..8].try_into().unwrap());
    if magic != PROC_PRX_PARAM_MAGIC {
        return Err(Error::Format(format!(
            "sys_proc_prx_param at {:#x}: magic {magic:#010x} is not {PROC_PRX_PARAM_MAGIC:#010x}",
            ph.p_vaddr
        )));
    }
    let start = u32::from_be_bytes(header[0x18..0x1c].try_into().unwrap()) as u64;
    let end = u32::from_be_bytes(header[0x1c..0x20].try_into().unwrap()) as u64;
    if start == 0 && end == 0 {
        return Ok(Vec::new());
    }
    if end < start {
        return Err(Error::Format(format!(
            "sys_proc_prx_param at {:#x}: libstub end {end:#x} is before start {start:#x}",
            ph.p_vaddr
        )));
    }
    let mut imports = Vec::new();
    let mut va = start;
    while va < end {
        if end - va < LIBSTUB_RECORD_SIZE as u64 {
            return Err(Error::Format(format!(
                "PRX libstub table {start:#x}..{end:#x}: truncated record at {va:#x} ({} bytes left)",
                end - va
            )));
        }
        let rec = read_mapped(memory, va, LIBSTUB_RECORD_SIZE, "PRX libstub record")?;
        let size = rec[0] as u64;
        if size == 0 {
            break;
        }
        if size < LIBSTUB_RECORD_SIZE as u64 {
            return Err(Error::Format(format!(
                "PRX libstub record at {va:#x}: size {size:#x} is smaller than {LIBSTUB_RECORD_SIZE:#x}"
            )));
        }
        let next = va.checked_add(size).ok_or_else(|| {
            Error::Format(format!("PRX libstub record at {va:#x}: size {size:#x} overflows"))
        })?;
        if next > end {
            return Err(Error::Format(format!(
                "PRX libstub record at {va:#x}: size {size:#x} runs past table end {end:#x}"
            )));
        }
        let nfunc = u16::from_be_bytes([rec[6], rec[7]]) as usize;
        let nvars = u16::from_be_bytes([rec[8], rec[9]]) as usize;
        let ntls = u16::from_be_bytes([rec[10], rec[11]]) as usize;
        if nvars != 0 || ntls != 0 {
            return Err(Error::Unsupported(format!(
                "PRX libstub record at {va:#x}: variable/TLS imports are not implemented (num_vars={nvars}, num_tls={ntls})"
            )));
        }
        if nfunc == 0 {
            va = next;
            continue;
        }
        let name_ptr = u32::from_be_bytes(rec[0x10..0x14].try_into().unwrap()) as u64;
        let nid_tbl = u32::from_be_bytes(rec[0x14..0x18].try_into().unwrap()) as u64;
        let stub_tbl = u32::from_be_bytes(rec[0x18..0x1c].try_into().unwrap()) as u64;
        if nid_tbl == 0 || stub_tbl == 0 {
            return Err(Error::Format(format!(
                "PRX libstub record at {va:#x}: null NID or stub table pointer"
            )));
        }
        if nid_tbl % 4 != 0 || stub_tbl % 4 != 0 {
            return Err(Error::Format(format!(
                "PRX libstub record at {va:#x}: NID table {nid_tbl:#x} or stub table {stub_tbl:#x} is not 4-byte aligned"
            )));
        }
        let library = read_cstr(memory, name_ptr, "PRX library name")?;
        if library.is_empty() {
            return Err(Error::Format(format!(
                "PRX libstub record at {va:#x}: empty library name"
            )));
        }
        for i in 0..nfunc as u64 {
            let nid_addr = nid_tbl.checked_add(i * 4).ok_or_else(|| {
                Error::Format(format!("PRX import {library}: NID table address overflow"))
            })?;
            let slot = stub_tbl.checked_add(i * 4).ok_or_else(|| {
                Error::Format(format!("PRX import {library}: stub table address overflow"))
            })?;
            let nid = read_u32_mapped(memory, nid_addr, &format!("PRX NID for {library}"))?;
            let stub = read_u32_mapped(memory, slot, &format!("PRX stub slot for {library}"))? as u64;
            if stub == 0 {
                return Err(Error::Format(format!(
                    "PRX import {library}: stub slot {slot:#x} (NID {nid:#010x}) holds null"
                )));
            }
            if stub % 4 != 0 {
                return Err(Error::Format(format!(
                    "PRX import {library}: stub {stub:#x} (NID {nid:#010x}) is not 4-byte aligned"
                )));
            }
            for off in (0..0x20u64).step_by(4) {
                if !memory.is_mapped(stub + off) {
                    return Err(Error::Format(format!(
                        "PRX import {library}: stub {stub:#x}..+0x20 (NID {nid:#010x}) is not mapped"
                    )));
                }
            }
            imports.push(PrxImport {
                library: library.clone(),
                nid,
                stub,
                slot,
            });
        }
        va = next;
    }
    Ok(imports)
}

/// Page-rounded size helper for the fixed HLE descriptor and stub regions.
pub(crate) fn mapped_region_pages(base: u64, len: u64) -> impl Iterator<Item = u64> {
    let first = base & !(PAGE_SIZE as u64 - 1);
    let last = if len == 0 {
        first
    } else {
        (base + len - 1) & !(PAGE_SIZE as u64 - 1)
    };
    (0..).map_while(move |i| {
        let page = first.checked_add(i * PAGE_SIZE as u64)?;
        (page <= last).then_some(page)
    })
}
