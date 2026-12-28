use std::collections::HashMap;

use crate::types::Processor;

pub(crate) type Id = u32;

pub(crate) mod op {
    pub(crate) const EXTENSION: u16 = 10;
    pub(crate) const EXT_INST_IMPORT: u16 = 11;
    pub(crate) const EXT_INST: u16 = 12;
    pub(crate) const MEMORY_MODEL: u16 = 14;
    pub(crate) const ENTRY_POINT: u16 = 15;
    pub(crate) const EXECUTION_MODE: u16 = 16;
    pub(crate) const CAPABILITY: u16 = 17;
    pub(crate) const TYPE_VOID: u16 = 19;
    pub(crate) const TYPE_BOOL: u16 = 20;
    pub(crate) const TYPE_INT: u16 = 21;
    pub(crate) const TYPE_FLOAT: u16 = 22;
    pub(crate) const TYPE_VECTOR: u16 = 23;
    pub(crate) const TYPE_MATRIX: u16 = 24;
    pub(crate) const TYPE_IMAGE: u16 = 25;
    pub(crate) const TYPE_SAMPLER: u16 = 26;
    pub(crate) const TYPE_SAMPLED_IMAGE: u16 = 27;
    pub(crate) const TYPE_ARRAY: u16 = 28;
    pub(crate) const TYPE_RUNTIME_ARRAY: u16 = 29;
    pub(crate) const TYPE_STRUCT: u16 = 30;
    pub(crate) const TYPE_POINTER: u16 = 32;
    pub(crate) const TYPE_FUNCTION: u16 = 33;
    pub(crate) const CONSTANT_TRUE: u16 = 41;
    pub(crate) const CONSTANT_FALSE: u16 = 42;
    pub(crate) const CONSTANT: u16 = 43;
    pub(crate) const CONSTANT_COMPOSITE: u16 = 44;
    pub(crate) const CONSTANT_NULL: u16 = 46;
    pub(crate) const FUNCTION: u16 = 54;
    pub(crate) const FUNCTION_END: u16 = 56;
    pub(crate) const VARIABLE: u16 = 59;
    pub(crate) const IMAGE_TEXEL_POINTER: u16 = 60;
    pub(crate) const LOAD: u16 = 61;
    pub(crate) const STORE: u16 = 62;
    pub(crate) const ACCESS_CHAIN: u16 = 65;
    pub(crate) const BYTE_POINTER: u16 = 5398;
    pub(crate) const ARRAY_LENGTH: u16 = 68;
    pub(crate) const DECORATE: u16 = 71;
    pub(crate) const MEMBER_DECORATE: u16 = 72;
    pub(crate) const VECTOR_EXTRACT_DYNAMIC: u16 = 77;
    pub(crate) const VECTOR_SHUFFLE: u16 = 79;
    pub(crate) const COMPOSITE_CONSTRUCT: u16 = 80;
    pub(crate) const COMPOSITE_EXTRACT: u16 = 81;
    pub(crate) const COMPOSITE_INSERT: u16 = 82;
    pub(crate) const SAMPLED_IMAGE: u16 = 86;
    pub(crate) const IMAGE_SAMPLE_IMPLICIT: u16 = 87;
    pub(crate) const IMAGE_SAMPLE_EXPLICIT: u16 = 88;
    pub(crate) const IMAGE_SAMPLE_DREF_IMPLICIT: u16 = 89;
    pub(crate) const IMAGE_SAMPLE_DREF_EXPLICIT: u16 = 90;
    pub(crate) const IMAGE_FETCH: u16 = 95;
    pub(crate) const IMAGE_GATHER: u16 = 96;
    pub(crate) const IMAGE_DREF_GATHER: u16 = 97;
    pub(crate) const IMAGE_READ: u16 = 98;
    pub(crate) const IMAGE: u16 = 100;
    pub(crate) const IMAGE_WRITE: u16 = 99;
    pub(crate) const IMAGE_QUERY_SIZE_LOD: u16 = 103;
    pub(crate) const IMAGE_QUERY_SIZE: u16 = 104;
    pub(crate) const IMAGE_QUERY_LOD: u16 = 105;
    pub(crate) const IMAGE_QUERY_LEVELS: u16 = 106;
    pub(crate) const IMAGE_QUERY_SAMPLES: u16 = 107;
    pub(crate) const CONVERT_F_TO_U: u16 = 109;
    pub(crate) const CONVERT_F_TO_S: u16 = 110;
    pub(crate) const CONVERT_S_TO_F: u16 = 111;
    pub(crate) const CONVERT_U_TO_F: u16 = 112;
    pub(crate) const F_CONVERT: u16 = 115;
    pub(crate) const BITCAST: u16 = 124;
    pub(crate) const S_NEGATE: u16 = 126;
    pub(crate) const F_NEGATE: u16 = 127;
    pub(crate) const I_ADD: u16 = 128;
    pub(crate) const F_ADD: u16 = 129;
    pub(crate) const I_SUB: u16 = 130;
    pub(crate) const F_MUL: u16 = 133;
    pub(crate) const I_MUL: u16 = 132;
    pub(crate) const U_DIV: u16 = 134;
    pub(crate) const F_DIV: u16 = 136;
    pub(crate) const U_MOD: u16 = 137;
    pub(crate) const DOT: u16 = 148;
    pub(crate) const I_ADD_CARRY: u16 = 149;
    pub(crate) const I_SUB_BORROW: u16 = 150;
    pub(crate) const U_MUL_EXTENDED: u16 = 151;
    pub(crate) const S_MUL_EXTENDED: u16 = 152;
    pub(crate) const LOGICAL_AND: u16 = 167;
    pub(crate) const SELECT: u16 = 169;
    pub(crate) const I_EQUAL: u16 = 170;
    pub(crate) const I_NOT_EQUAL: u16 = 171;
    pub(crate) const S_GREATER_EQUAL: u16 = 175;
    pub(crate) const U_GREATER_EQUAL: u16 = 174;
    pub(crate) const U_LESS_THAN: u16 = 176;
    pub(crate) const S_LESS_THAN: u16 = 177;
    pub(crate) const F_ORD_EQUAL: u16 = 180;
    pub(crate) const F_UNORD_NOT_EQUAL: u16 = 183;
    pub(crate) const F_ORD_LESS_THAN: u16 = 184;
    pub(crate) const F_ORD_GREATER_EQUAL: u16 = 190;
    pub(crate) const SHIFT_RIGHT_LOGICAL: u16 = 194;
    pub(crate) const SHIFT_RIGHT_ARITHMETIC: u16 = 195;
    pub(crate) const SHIFT_LEFT_LOGICAL: u16 = 196;
    pub(crate) const BITWISE_OR: u16 = 197;
    pub(crate) const BITWISE_XOR: u16 = 198;
    pub(crate) const BITWISE_AND: u16 = 199;
    pub(crate) const NOT: u16 = 200;
    pub(crate) const BIT_FIELD_INSERT: u16 = 201;
    pub(crate) const BIT_FIELD_S_EXTRACT: u16 = 202;
    pub(crate) const BIT_FIELD_U_EXTRACT: u16 = 203;
    pub(crate) const BIT_REVERSE: u16 = 204;
    pub(crate) const BIT_COUNT: u16 = 205;
    pub(crate) const DPDX: u16 = 207;
    pub(crate) const DPDY: u16 = 208;
    pub(crate) const DPDX_FINE: u16 = 210;
    pub(crate) const DPDY_FINE: u16 = 211;
    pub(crate) const DPDX_COARSE: u16 = 213;
    pub(crate) const DPDY_COARSE: u16 = 214;
    pub(crate) const EMIT_VERTEX: u16 = 218;
    pub(crate) const END_PRIMITIVE: u16 = 219;
    pub(crate) const EMIT_STREAM_VERTEX: u16 = 220;
    pub(crate) const END_STREAM_PRIMITIVE: u16 = 221;
    pub(crate) const CONTROL_BARRIER: u16 = 224;
    pub(crate) const MEMORY_BARRIER: u16 = 225;
    pub(crate) const ATOMIC_EXCHANGE: u16 = 229;
    pub(crate) const ATOMIC_COMPARE_EXCHANGE: u16 = 230;
    pub(crate) const ATOMIC_I_ADD: u16 = 234;
    pub(crate) const ATOMIC_I_SUB: u16 = 235;
    pub(crate) const ATOMIC_S_MIN: u16 = 236;
    pub(crate) const ATOMIC_U_MIN: u16 = 237;
    pub(crate) const ATOMIC_S_MAX: u16 = 238;
    pub(crate) const ATOMIC_U_MAX: u16 = 239;
    pub(crate) const ATOMIC_AND: u16 = 240;
    pub(crate) const ATOMIC_OR: u16 = 241;
    pub(crate) const ATOMIC_XOR: u16 = 242;
    pub(crate) const LOOP_MERGE: u16 = 246;
    pub(crate) const SELECTION_MERGE: u16 = 247;
    pub(crate) const LABEL: u16 = 248;
    pub(crate) const BRANCH: u16 = 249;
    pub(crate) const BRANCH_CONDITIONAL: u16 = 250;
    pub(crate) const SWITCH: u16 = 251;
    pub(crate) const RETURN: u16 = 253;
    pub(crate) const UNREACHABLE: u16 = 255;
    pub(crate) const BEGIN_INTERLOCK: u16 = 5364;
    pub(crate) const END_INTERLOCK: u16 = 5365;
    pub(crate) const DEMOTE: u16 = 5380;
    pub(crate) const IS_NAN: u16 = 156;
    pub(crate) const IS_INFINITE: u16 = 157;
    pub(crate) const S_DIV: u16 = 135;
    pub(crate) const S_REM: u16 = 138;
    pub(crate) const F_SUB: u16 = 131;
    pub(crate) const F_REM: u16 = 140;
    pub(crate) const U_CONVERT: u16 = 113;
    pub(crate) const S_CONVERT: u16 = 114;
    pub(crate) const LOGICAL_EQUAL: u16 = 164;
    pub(crate) const LOGICAL_NOT_EQUAL: u16 = 165;
    pub(crate) const LOGICAL_OR: u16 = 166;
    pub(crate) const LOGICAL_NOT: u16 = 168;
    pub(crate) const S_GREATER_THAN: u16 = 173;
    pub(crate) const U_GREATER_THAN: u16 = 172;
    pub(crate) const U_LESS_EQUAL: u16 = 178;
    pub(crate) const S_LESS_EQUAL: u16 = 179;
    pub(crate) const F_UNORD_EQUAL: u16 = 181;
    pub(crate) const F_ORD_NOT_EQUAL: u16 = 182;
    pub(crate) const F_UNORD_LESS_THAN: u16 = 185;
    pub(crate) const F_ORD_GREATER_THAN: u16 = 186;
    pub(crate) const F_UNORD_GREATER_THAN: u16 = 187;
    pub(crate) const F_ORD_LESS_EQUAL: u16 = 188;
    pub(crate) const F_UNORD_LESS_EQUAL: u16 = 189;
    pub(crate) const F_UNORD_GREATER_EQUAL: u16 = 191;
    pub(crate) const S_DOT: u16 = 4450;
    pub(crate) const U_DOT: u16 = 4451;
    pub(crate) const IS_HELPER: u16 = 5381;
    pub(crate) const SPARSE_RESIDENT: u16 = 316;
    pub(crate) const TRACE_RAY: u16 = 4445;
    pub(crate) const EXECUTE_CALLABLE: u16 = 4446;
    pub(crate) const SCENE_FROM_ADDRESS: u16 = 4447;
    pub(crate) const IGNORE_HIT: u16 = 4448;
    pub(crate) const TERMINATE_RAY: u16 = 4449;
    pub(crate) const EMIT_MESH_TASKS: u16 = 5294;
    pub(crate) const SET_MESH_OUTPUTS: u16 = 5295;
    pub(crate) const REPORT_HIT: u16 = 5334;
    pub(crate) const TYPE_SCENE: u16 = 5341;
    pub(crate) const TYPE_RAY_QUERY: u16 = 4472;
    pub(crate) const QUERY_BEGIN: u16 = 4473;
    pub(crate) const QUERY_END: u16 = 4474;
    pub(crate) const QUERY_GENERATE: u16 = 4475;
    pub(crate) const QUERY_CONFIRM: u16 = 4476;
    pub(crate) const QUERY_PROCEED: u16 = 4477;
    pub(crate) const QUERY_HIT_TYPE: u16 = 4479;
    pub(crate) const QUERY_LEAST_T: u16 = 6016;
    pub(crate) const QUERY_FLAGS: u16 = 6017;
    pub(crate) const QUERY_HIT_T: u16 = 6018;
    pub(crate) const QUERY_INSTANCE_ID: u16 = 6019;
    pub(crate) const QUERY_INSTANCE_INDEX: u16 = 6020;
    pub(crate) const QUERY_CONTRIBUTION: u16 = 6021;
    pub(crate) const QUERY_GEOMETRY: u16 = 6022;
    pub(crate) const QUERY_PRIMITIVE: u16 = 6023;
    pub(crate) const QUERY_BARYCENTRICS: u16 = 6024;
    pub(crate) const QUERY_FRONT_FACE: u16 = 6025;
    pub(crate) const QUERY_BOX_IS_OPAQUE: u16 = 6026;
    pub(crate) const QUERY_OBJECT_DIRECTION: u16 = 6027;
    pub(crate) const QUERY_OBJECT_ORIGIN: u16 = 6028;
    pub(crate) const QUERY_WORLD_DIRECTION: u16 = 6029;
    pub(crate) const QUERY_WORLD_ORIGIN: u16 = 6030;
    pub(crate) const QUERY_OBJECT_TO_WORLD: u16 = 6031;
    pub(crate) const QUERY_WORLD_TO_OBJECT: u16 = 6032;

    pub(crate) fn sparse(operation: u16) -> Option<u16> {
        const FIRST_SAMPLE: u16 = 305;
        const FIRST_FETCH: u16 = 313;
        const READ: u16 = 320;
        match operation {
            IMAGE_SAMPLE_IMPLICIT..=IMAGE_SAMPLE_DREF_EXPLICIT => {
                Some(operation - IMAGE_SAMPLE_IMPLICIT + FIRST_SAMPLE)
            }
            IMAGE_FETCH..=IMAGE_DREF_GATHER => Some(operation - IMAGE_FETCH + FIRST_FETCH),
            IMAGE_READ => Some(READ),
            _ => None,
        }
    }
}

pub(crate) mod math {
    pub(crate) const ROUND_EVEN: u32 = 2;
    pub(crate) const TRUNC: u32 = 3;
    pub(crate) const F_ABS: u32 = 4;
    pub(crate) const FLOOR: u32 = 8;
    pub(crate) const CEIL: u32 = 9;
    pub(crate) const FRACT: u32 = 10;
    pub(crate) const TAN: u32 = 15;
    pub(crate) const ASIN: u32 = 16;
    pub(crate) const ACOS: u32 = 17;
    pub(crate) const ATAN: u32 = 18;
    pub(crate) const SINH: u32 = 19;
    pub(crate) const COSH: u32 = 20;
    pub(crate) const TANH: u32 = 21;
    pub(crate) const SIN: u32 = 13;
    pub(crate) const COS: u32 = 14;
    pub(crate) const EXP2: u32 = 29;
    pub(crate) const LOG2: u32 = 30;
    pub(crate) const SQRT: u32 = 31;
    pub(crate) const INVERSE_SQRT: u32 = 32;
    pub(crate) const U_MIN: u32 = 38;
    pub(crate) const S_MIN: u32 = 39;
    pub(crate) const U_MAX: u32 = 41;
    pub(crate) const S_MAX: u32 = 42;
    pub(crate) const FMA: u32 = 50;
    pub(crate) const PACK_HALF: u32 = 58;
    pub(crate) const UNPACK_HALF: u32 = 62;
    pub(crate) const FIND_LSB: u32 = 73;
    pub(crate) const FIND_S_MSB: u32 = 74;
    pub(crate) const FIND_U_MSB: u32 = 75;
    pub(crate) const INTERPOLATE_CENTROID: u32 = 76;
    pub(crate) const INTERPOLATE_SAMPLE: u32 = 77;
    pub(crate) const INTERPOLATE_OFFSET: u32 = 78;
    pub(crate) const N_MIN: u32 = 79;
    pub(crate) const N_MAX: u32 = 80;
    pub(crate) const N_CLAMP: u32 = 81;
}

pub(crate) mod group {
    pub(crate) const ELECT: u16 = 333;
    pub(crate) const ALL: u16 = 334;
    pub(crate) const ANY: u16 = 335;
    pub(crate) const ALL_EQUAL: u16 = 336;
    pub(crate) const BROADCAST_FIRST: u16 = 338;
    pub(crate) const BALLOT: u16 = 339;
    pub(crate) const BALLOT_COUNT: u16 = 342;
    pub(crate) const SHUFFLE: u16 = 345;
    pub(crate) const I_ADD: u16 = 349;
    pub(crate) const F_ADD: u16 = 350;
    pub(crate) const I_MUL: u16 = 351;
    pub(crate) const F_MUL: u16 = 352;
    pub(crate) const S_MIN: u16 = 353;
    pub(crate) const U_MIN: u16 = 354;
    pub(crate) const F_MIN: u16 = 355;
    pub(crate) const S_MAX: u16 = 356;
    pub(crate) const U_MAX: u16 = 357;
    pub(crate) const F_MAX: u16 = 358;
    pub(crate) const AND: u16 = 359;
    pub(crate) const OR: u16 = 360;
    pub(crate) const XOR: u16 = 361;
    pub(crate) const QUAD_BROADCAST: u16 = 365;
    pub(crate) const QUAD_SWAP: u16 = 366;
    pub(crate) const PARTITION: u16 = 5296;
}

pub(crate) mod storage {
    pub(crate) const UNIFORM_CONSTANT: u32 = 0;
    pub(crate) const INPUT: u32 = 1;
    pub(crate) const UNIFORM: u32 = 2;
    pub(crate) const OUTPUT: u32 = 3;
    pub(crate) const WORKGROUP: u32 = 4;
    pub(crate) const PRIVATE: u32 = 6;
    pub(crate) const FUNCTION: u32 = 7;
    pub(crate) const PUSH_CONSTANT: u32 = 9;
    pub(crate) const IMAGE: u32 = 11;
    pub(crate) const PHYSICAL: u32 = 5349;
    pub(crate) const STORAGE_BUFFER: u32 = 12;
    pub(crate) const CALLABLE: u32 = 5328;
    pub(crate) const INCOMING_CALLABLE: u32 = 5329;
    pub(crate) const PAYLOAD: u32 = 5338;
    pub(crate) const HIT_ATTRIBUTE: u32 = 5339;
    pub(crate) const INCOMING_PAYLOAD: u32 = 5342;
    pub(crate) const RECORD: u32 = 5343;
    pub(crate) const TASK_PAYLOAD: u32 = 5402;
}

pub(crate) mod decoration {
    pub(crate) const BLOCK: u32 = 2;
    pub(crate) const ARRAY_STRIDE: u32 = 6;
    pub(crate) const BUILT_IN: u32 = 11;
    pub(crate) const NO_PERSPECTIVE: u32 = 13;
    pub(crate) const FLAT: u32 = 14;
    pub(crate) const PATCH: u32 = 15;
    pub(crate) const CENTROID: u32 = 16;
    pub(crate) const SAMPLE: u32 = 17;
    pub(crate) const RESTRICT: u32 = 19;
    pub(crate) const COHERENT: u32 = 23;
    pub(crate) const NON_WRITABLE: u32 = 24;
    pub(crate) const STREAM: u32 = 29;
    pub(crate) const LOCATION: u32 = 30;
    pub(crate) const INDEX: u32 = 32;
    pub(crate) const BINDING: u32 = 33;
    pub(crate) const DESCRIPTOR_SET: u32 = 34;
    pub(crate) const OFFSET: u32 = 35;
    pub(crate) const TRANSFORM_BUFFER: u32 = 36;
    pub(crate) const TRANSFORM_STRIDE: u32 = 37;
    pub(crate) const NO_CONTRACTION: u32 = 42;
    pub(crate) const PER_PRIMITIVE: u32 = 5271;
    pub(crate) const PER_VERTEX: u32 = 5285;
    pub(crate) const NON_UNIFORM: u32 = 5300;
}

pub(crate) mod built_in {
    pub(crate) const POSITION: u32 = 0;
    pub(crate) const CLIP_DISTANCE: u32 = 3;
    pub(crate) const CULL_DISTANCE: u32 = 4;
    pub(crate) const INSTANCE_ID: u32 = 6;
    pub(crate) const PRIMITIVE_ID: u32 = 7;
    pub(crate) const INVOCATION_ID: u32 = 8;
    pub(crate) const LAYER: u32 = 9;
    pub(crate) const VIEWPORT_INDEX: u32 = 10;
    pub(crate) const TESS_LEVEL_OUTER: u32 = 11;
    pub(crate) const TESS_LEVEL_INNER: u32 = 12;
    pub(crate) const TESS_COORD: u32 = 13;
    pub(crate) const FRAG_COORD: u32 = 15;
    pub(crate) const FRONT_FACING: u32 = 17;
    pub(crate) const SAMPLE_ID: u32 = 18;
    pub(crate) const SAMPLE_MASK: u32 = 20;
    pub(crate) const FRAG_DEPTH: u32 = 22;
    pub(crate) const WORKGROUP_ID: u32 = 26;
    pub(crate) const LOCAL_INVOCATION_ID: u32 = 27;
    pub(crate) const GLOBAL_INVOCATION_ID: u32 = 28;
    pub(crate) const LOCAL_INVOCATION_INDEX: u32 = 29;
    pub(crate) const SUBGROUP_SIZE: u32 = 36;
    pub(crate) const SUBGROUP_INVOCATION: u32 = 41;
    pub(crate) const VERTEX_INDEX: u32 = 42;
    pub(crate) const INSTANCE_INDEX: u32 = 43;
    pub(crate) const BASE_VERTEX: u32 = 4424;
    pub(crate) const BASE_INSTANCE: u32 = 4425;
    pub(crate) const FRAG_STENCIL: u32 = 5014;
    pub(crate) const FULLY_COVERED: u32 = 5264;
    pub(crate) const BARYCENTRICS: u32 = 5286;
    pub(crate) const BARYCENTRICS_ON_SCREEN: u32 = 5287;
    pub(crate) const PRIMITIVE_SHADING_RATE: u32 = 4432;
    pub(crate) const SHADING_RATE: u32 = 4444;
    pub(crate) const LINE_INDICES: u32 = 5295;
    pub(crate) const TRIANGLE_INDICES: u32 = 5296;
    pub(crate) const CULL_PRIMITIVE: u32 = 5299;
    pub(crate) const LAUNCH_ID: u32 = 5319;
    pub(crate) const LAUNCH_SIZE: u32 = 5320;
    pub(crate) const WORLD_RAY_ORIGIN: u32 = 5321;
    pub(crate) const WORLD_RAY_DIRECTION: u32 = 5322;
    pub(crate) const OBJECT_RAY_ORIGIN: u32 = 5323;
    pub(crate) const OBJECT_RAY_DIRECTION: u32 = 5324;
    pub(crate) const RAY_LEAST_T: u32 = 5325;
    pub(crate) const RAY_GREATEST_T: u32 = 5326;
    pub(crate) const INSTANCE_CUSTOM_INDEX: u32 = 5327;
    pub(crate) const OBJECT_TO_WORLD: u32 = 5330;
    pub(crate) const WORLD_TO_OBJECT: u32 = 5331;
    pub(crate) const HIT_KIND: u32 = 5333;
    pub(crate) const RAY_FLAGS: u32 = 5351;
    pub(crate) const RAY_GEOMETRY: u32 = 5352;
}

pub(crate) mod capability {
    pub(crate) const SHADER: u32 = 1;
    pub(crate) const GEOMETRY: u32 = 2;
    pub(crate) const TESSELLATION: u32 = 3;
    pub(crate) const FLOAT64: u32 = 10;
    pub(crate) const IMAGE_GATHER_EXTENDED: u32 = 25;
    pub(crate) const STORAGE_MULTISAMPLED: u32 = 27;
    pub(crate) const IMAGE_ARRAY_MULTISAMPLED: u32 = 48;
    pub(crate) const CLIP_DISTANCE: u32 = 32;
    pub(crate) const CULL_DISTANCE: u32 = 33;
    pub(crate) const IMAGE_CUBE_ARRAY: u32 = 34;
    pub(crate) const SAMPLE_RATE_SHADING: u32 = 35;
    pub(crate) const SPARSE_RESIDENCY: u32 = 41;
    pub(crate) const SAMPLED_1D: u32 = 43;
    pub(crate) const IMAGE_1D: u32 = 44;
    pub(crate) const SAMPLED_CUBE_ARRAY: u32 = 45;
    pub(crate) const SAMPLED_BUFFER: u32 = 46;
    pub(crate) const IMAGE_BUFFER: u32 = 47;
    pub(crate) const IMAGE_QUERY: u32 = 50;
    pub(crate) const DERIVATIVE_CONTROL: u32 = 51;
    pub(crate) const INTERPOLATION_FUNCTION: u32 = 52;
    pub(crate) const TRANSFORM_FEEDBACK: u32 = 53;
    pub(crate) const GEOMETRY_STREAMS: u32 = 54;
    pub(crate) const STORAGE_READ_WITHOUT_FORMAT: u32 = 55;
    pub(crate) const STORAGE_WRITE_WITHOUT_FORMAT: u32 = 56;
    pub(crate) const MULTI_VIEWPORT: u32 = 57;
    pub(crate) const DRAW_PARAMETERS: u32 = 4427;
    pub(crate) const SHADER_LAYER: u32 = 69;
    pub(crate) const SHADER_VIEWPORT_INDEX: u32 = 70;
    pub(crate) const NON_UNIFORM: u32 = 5301;
    pub(crate) const RUNTIME_DESCRIPTOR_ARRAY: u32 = 5302;
    pub(crate) const UNIFORM_TEXELS_NON_UNIFORM: u32 = 5311;
    pub(crate) const STORAGE_TEXELS_NON_UNIFORM: u32 = 5312;
    pub(crate) const UNIFORM_BUFFERS_NON_UNIFORM: u32 = 5306;
    pub(crate) const SAMPLED_IMAGES_NON_UNIFORM: u32 = 5307;
    pub(crate) const STORAGE_BUFFERS_NON_UNIFORM: u32 = 5308;
    pub(crate) const STORAGE_IMAGES_NON_UNIFORM: u32 = 5309;
    pub(crate) const PHYSICAL_ADDRESSES: u32 = 5347;
    pub(crate) const DEMOTE: u32 = 5379;
    pub(crate) const FLOAT16: u32 = 9;
    pub(crate) const INT64: u32 = 11;
    pub(crate) const INT16: u32 = 22;
    pub(crate) const INT64_ATOMICS: u32 = 12;
    pub(crate) const STORAGE_16_BIT: u32 = 4433;
    pub(crate) const PACKED_DOT: u32 = 6018;
    pub(crate) const DOT: u32 = 6019;
    pub(crate) const MIN_LOD: u32 = 42;
    pub(crate) const GROUP: u32 = 61;
    pub(crate) const GROUP_VOTE: u32 = 62;
    pub(crate) const GROUP_ARITHMETIC: u32 = 63;
    pub(crate) const GROUP_BALLOT: u32 = 64;
    pub(crate) const GROUP_SHUFFLE: u32 = 65;
    pub(crate) const GROUP_QUAD: u32 = 68;
    pub(crate) const GROUP_PARTITIONED: u32 = 5297;
    pub(crate) const FULLY_COVERED: u32 = 5265;
    pub(crate) const INT64_IMAGES: u32 = 5016;
    pub(crate) const BARYCENTRICS: u32 = 5284;
    pub(crate) const STENCIL_OUTPUT: u32 = 5013;
    pub(crate) const PIXEL_INTERLOCK: u32 = 5378;
    pub(crate) const DERIVATIVES_IN_QUADS: u32 = 5288;
    pub(crate) const DERIVATIVES_IN_LINES: u32 = 5350;
    pub(crate) const BYTE_POINTERS: u32 = 5414;
    pub(crate) const SHADING_RATE: u32 = 4422;
    pub(crate) const MESHES: u32 = 5283;
    pub(crate) const RAY_QUERY: u32 = 4472;
    pub(crate) const RAY_CULLING: u32 = 4478;
    pub(crate) const RAY_TRACING: u32 = 4479;
    pub(crate) const SPECIAL_NUMBERS: u32 = 4466;

    pub(super) fn extension_of(capability: u32, of_khronos: bool) -> Option<&'static str> {
        Some(match capability {
            GROUP_PARTITIONED => "SPV_NV_shader_subgroup_partitioned",
            FULLY_COVERED => "SPV_EXT_fragment_fully_covered",
            INT64_IMAGES => "SPV_EXT_shader_image_int64",
            STENCIL_OUTPUT => "SPV_EXT_shader_stencil_export",
            BARYCENTRICS => "SPV_KHR_fragment_shader_barycentric",
            PIXEL_INTERLOCK => "SPV_EXT_fragment_shader_interlock",
            DERIVATIVES_IN_QUADS | DERIVATIVES_IN_LINES if of_khronos => {
                "SPV_KHR_compute_shader_derivatives"
            }
            DERIVATIVES_IN_QUADS | DERIVATIVES_IN_LINES => "SPV_NV_compute_shader_derivatives",
            BYTE_POINTERS => "SPV_NV_raw_access_chains",
            SHADING_RATE => "SPV_KHR_fragment_shading_rate",
            MESHES => "SPV_EXT_mesh_shader",
            RAY_QUERY => "SPV_KHR_ray_query",
            RAY_TRACING => "SPV_KHR_ray_tracing",
            _ => return None,
        })
    }
}

#[derive(Debug, Default)]
pub(crate) struct Builder {
    next: Id,
    derives_as_khronos: bool,
    capabilities: Vec<u32>,
    imports: Vec<u32>,
    modes: Vec<u32>,
    decorations: Vec<u32>,
    globals: Vec<u32>,
    variables: Vec<u32>,
    body: Vec<u32>,
    known: HashMap<Vec<u32>, Id>,
    math: Id,
    has_addresses: bool,
    pub(crate) interface: Vec<Id>,
}

fn instruction(to: &mut Vec<u32>, operation: u16, operands: &[u32]) {
    to.push((operands.len() as u32 + 1) << 16 | u32::from(operation));
    to.extend(operands);
}

fn text(text: &str) -> Vec<u32> {
    let mut bytes = text.as_bytes().to_vec();
    bytes.push(0);
    bytes.resize(bytes.len().next_multiple_of(4), 0);
    bytes
        .as_chunks()
        .0
        .iter()
        .map(|word| u32::from_le_bytes(*word))
        .collect()
}

impl Builder {
    pub(crate) fn new(processor: Processor) -> Self {
        let mut builder = Self {
            next: 1,
            derives_as_khronos: processor.derives_as_khronos,
            ..Self::default()
        };
        builder.math = builder.id();
        let mut import = vec![builder.math];
        import.extend(text("GLSL.std.450"));
        instruction(&mut builder.imports, op::EXT_INST_IMPORT, &import);
        builder.capability(capability::SHADER);
        builder
    }

    pub(crate) fn id(&mut self) -> Id {
        self.next += 1;
        self.next - 1
    }

    pub(crate) fn capability(&mut self, capability: u32) {
        let is_known = self
            .capabilities
            .as_chunks::<2>()
            .0
            .iter()
            .any(|known| known[1] == capability);
        if !is_known {
            instruction(&mut self.capabilities, op::CAPABILITY, &[capability]);
        }
    }

    pub(crate) fn decorate(&mut self, target: Id, decoration: u32, values: &[u32]) {
        let mut operands = vec![target, decoration];
        operands.extend(values);
        instruction(&mut self.decorations, op::DECORATE, &operands);
    }

    pub(crate) fn decorate_member(&mut self, target: Id, member: u32, decoration: &[u32]) {
        let mut operands = vec![target, member];
        operands.extend(decoration);
        instruction(&mut self.decorations, op::MEMBER_DECORATE, &operands);
    }

    pub(crate) fn kind(&mut self, operation: u16, operands: &[u32]) -> Id {
        let mut key = vec![operation.into()];
        key.extend(operands);
        if let Some(known) = self.known.get(&key) {
            return *known;
        }
        let id = self.fresh_kind(operation, operands);
        self.known.insert(key, id);
        id
    }

    pub(crate) fn fresh_kind(&mut self, operation: u16, operands: &[u32]) -> Id {
        let id = self.id();
        let mut words = vec![id];
        words.extend(operands);
        instruction(&mut self.globals, operation, &words);
        id
    }

    pub(crate) fn constant(&mut self, operation: u16, kind: Id, values: &[u32]) -> Id {
        let mut key = vec![operation.into(), kind];
        key.extend(values);
        if let Some(known) = self.known.get(&key) {
            return *known;
        }
        let id = self.id();
        let mut words = vec![kind, id];
        words.extend(values);
        instruction(&mut self.globals, operation, &words);
        self.known.insert(key, id);
        id
    }

    pub(crate) fn global(&mut self, kind: Id, class: u32) -> Id {
        self.global_with(kind, class, None)
    }

    pub(crate) fn global_with(&mut self, kind: Id, class: u32, initial: Option<Id>) -> Id {
        let pointer = self.kind(op::TYPE_POINTER, &[class, kind]);
        let id = self.id();
        let mut operands = vec![pointer, id, class];
        operands.extend(initial);
        instruction(&mut self.globals, op::VARIABLE, &operands);
        self.interface.push(id);
        id
    }

    pub(crate) fn local(&mut self, kind: Id) -> Id {
        self.local_with(kind, None)
    }

    pub(crate) fn local_with(&mut self, kind: Id, initial: Option<Id>) -> Id {
        let pointer = self.kind(op::TYPE_POINTER, &[storage::FUNCTION, kind]);
        let id = self.id();
        let mut operands = vec![pointer, id, storage::FUNCTION];
        operands.extend(initial);
        instruction(&mut self.variables, op::VARIABLE, &operands);
        id
    }

    pub(crate) fn emit(&mut self, operation: u16, operands: &[u32]) {
        instruction(&mut self.body, operation, operands);
    }

    pub(crate) fn value(&mut self, operation: u16, kind: Id, operands: &[u32]) -> Id {
        let id = self.id();
        let mut words = vec![kind, id];
        words.extend(operands);
        self.emit(operation, &words);
        id
    }

    pub(crate) fn mathematics(&mut self, function: u32, kind: Id, operands: &[u32]) -> Id {
        let mut words = vec![self.math, function];
        words.extend(operands);
        self.value(op::EXT_INST, kind, &words)
    }

    pub(crate) fn label(&mut self, label: Id) {
        self.emit(op::LABEL, &[label]);
    }

    pub(crate) fn finish(mut self, model: u32) -> Vec<u32> {
        const MAGIC: u32 = 0x0723_0203;
        const VERSION: u32 = 0x0001_0600;
        const GLSL: u32 = 1;
        const LOGICAL: u32 = 0;
        const PHYSICAL_64: u32 = 5348;
        let addressing = if self.has_addresses {
            PHYSICAL_64
        } else {
            LOGICAL
        };
        let main = self.id();
        let start = self.id();
        let nothing = self.kind(op::TYPE_VOID, &[]);
        let signature = self.kind(op::TYPE_FUNCTION, &[nothing]);
        let mut entry = vec![model, main];
        entry.extend(text("main"));
        entry.extend(&self.interface);
        let mut words = vec![MAGIC, VERSION, 0, self.next, 0];
        words.extend(&self.capabilities);
        for capability in self.capabilities.as_chunks::<2>().0 {
            if let Some(name) = capability::extension_of(capability[1], self.derives_as_khronos) {
                instruction(&mut words, op::EXTENSION, &text(name));
            }
        }
        words.extend(&self.imports);
        instruction(&mut words, op::MEMORY_MODEL, &[addressing, GLSL]);
        instruction(&mut words, op::ENTRY_POINT, &entry);
        for mode in std::mem::take(&mut self.modes).split_inclusive(|word| *word == u32::MAX) {
            let mut operands = vec![main];
            operands.extend(&mode[..mode.len() - 1]);
            instruction(&mut words, op::EXECUTION_MODE, &operands);
        }
        words.extend(&self.decorations);
        words.extend(&self.globals);
        instruction(&mut words, op::FUNCTION, &[nothing, main, 0, signature]);
        instruction(&mut words, op::LABEL, &[start]);
        words.extend(&self.variables);
        words.extend(&self.body);
        instruction(&mut words, op::FUNCTION_END, &[]);
        words
    }

    pub(crate) fn needs_addresses(&mut self) {
        self.has_addresses = true;
        self.capability(capability::PHYSICAL_ADDRESSES);
    }

    pub(crate) fn mode(&mut self, mode: &[u32]) {
        self.modes.extend(mode);
        self.modes.push(u32::MAX);
    }
}
