pub(crate) type Register = u8;

/// What an instruction does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    /// Nothing the processor knows.
    Undefined,
    Nothing,
    /// The address of something near the instruction, or of its page.
    Address {
        rd: Register,
        is_page: bool,
        offset: i64,
    },
    /// Adds or subtracts a constant. Both registers may be the stack pointer.
    AddConstant {
        wide: bool,
        subtracts: bool,
        sets_flags: bool,
        rd: Register,
        rn: Register,
        value: u64,
    },
    LogicConstant {
        wide: bool,
        logic: Logic,
        rd: Register,
        rn: Register,
        value: u64,
    },
    MoveWide {
        wide: bool,
        kind: MoveWide,
        rd: Register,
        value: u16,
        shift: u8,
    },
    BitField {
        wide: bool,
        kind: BitField,
        rd: Register,
        rn: Register,
        rotation: u8,
        last: u8,
    },
    Extract {
        wide: bool,
        rd: Register,
        rn: Register,
        rm: Register,
        from: u8,
    },
    Logic {
        wide: bool,
        logic: Logic,
        inverts: bool,
        rd: Register,
        rn: Register,
        rm: Register,
        shift: Shift,
    },
    Add {
        wide: bool,
        subtracts: bool,
        sets_flags: bool,
        rd: Register,
        rn: Register,
        rm: Register,
        shift: Shift,
    },
    /// Adds a part of a register. The others may be the stack pointer.
    AddExtended {
        wide: bool,
        subtracts: bool,
        sets_flags: bool,
        rd: Register,
        rn: Register,
        rm: Register,
        extend: Extend,
        shift: u8,
    },
    AddCarry {
        wide: bool,
        subtracts: bool,
        sets_flags: bool,
        rd: Register,
        rn: Register,
        rm: Register,
    },
    CompareIf {
        wide: bool,
        subtracts: bool,
        rn: Register,
        with: Operand,
        condition: Condition,
        otherwise: u8,
    },
    Select {
        wide: bool,
        rd: Register,
        rn: Register,
        rm: Register,
        condition: Condition,
        inverts: bool,
        increments: bool,
    },
    Unary {
        wide: bool,
        kind: Unary,
        rd: Register,
        rn: Register,
    },
    Binary {
        wide: bool,
        kind: Binary,
        rd: Register,
        rn: Register,
        rm: Register,
    },
    Crc {
        size: u8,
        is_castagnoli: bool,
        rd: Register,
        rn: Register,
        rm: Register,
    },
    MultiplyAdd {
        wide: bool,
        subtracts: bool,
        rd: Register,
        rn: Register,
        rm: Register,
        ra: Register,
    },
    /// Multiplies halves of registers into a whole one.
    MultiplyAddLong {
        is_signed: bool,
        subtracts: bool,
        rd: Register,
        rn: Register,
        rm: Register,
        ra: Register,
    },
    MultiplyHigh {
        is_signed: bool,
        rd: Register,
        rn: Register,
        rm: Register,
    },
    Branch {
        links: bool,
        offset: i64,
    },
    BranchIf {
        condition: Condition,
        offset: i64,
    },
    CompareAndBranch {
        wide: bool,
        if_zero: bool,
        rt: Register,
        offset: i64,
    },
    TestAndBranch {
        bit: u8,
        if_zero: bool,
        rt: Register,
        offset: i64,
    },
    BranchTo {
        rn: Register,
        links: bool,
        returns: bool,
    },
    /// Calls the kernel.
    Supervisor,
    /// Stops for whoever looks after the program, with a number for them.
    Halt(u16),
    Break(u16),
    ReadSystem {
        rt: Register,
        register: u16,
    },
    WriteSystem {
        rt: Register,
        register: u16,
    },
    Barrier,
    ClearExclusive,
    /// The instructions at an address are others from now on.
    InvalidateInstructions {
        rt: Register,
    },
    ZeroBlock {
        rt: Register,
    },
    Load {
        size: u8,
        extend: LoadExtend,
        rt: Register,
        place: Place,
    },
    Store {
        size: u8,
        rt: Register,
        place: Place,
    },
    /// A store no later load of any thread may come before.
    StoreRelease {
        size: u8,
        rt: Register,
        place: Place,
    },
    LoadPair {
        size: u8,
        is_signed: bool,
        rt: Register,
        rt2: Register,
        place: Place,
    },
    StorePair {
        size: u8,
        rt: Register,
        rt2: Register,
        place: Place,
    },
    LoadLiteral {
        size: u8,
        is_signed: bool,
        rt: Register,
        offset: i64,
    },
    LoadVector {
        size: u8,
        rt: Register,
        place: Place,
    },
    StoreVector {
        size: u8,
        rt: Register,
        place: Place,
    },
    LoadVectorPair {
        size: u8,
        rt: Register,
        rt2: Register,
        place: Place,
    },
    StoreVectorPair {
        size: u8,
        rt: Register,
        rt2: Register,
        place: Place,
    },
    LoadVectorLiteral {
        size: u8,
        rt: Register,
        offset: i64,
    },
    LoadExclusive {
        size: u8,
        rt: Register,
        rt2: Option<Register>,
        rn: Register,
    },
    StoreExclusive {
        size: u8,
        rs: Register,
        rt: Register,
        rt2: Option<Register>,
        rn: Register,
    },
    Atomic {
        size: u8,
        kind: Atomic,
        rs: Register,
        rt: Register,
        rn: Register,
    },
    CompareAndSwap {
        size: u8,
        rs: Register,
        rt: Register,
        rn: Register,
    },
    CompareAndSwapPair {
        size: u8,
        rs: Register,
        rt: Register,
        rn: Register,
    },
    /// Loads or stores whole registers whose lanes may alternate in memory.
    Structures {
        loads: bool,
        full: bool,
        size: u8,
        /// How many registers there are for each place of a structure.
        repeats: u8,
        /// How many parts a structure has.
        parts: u8,
        rt: Register,
        rn: Register,
        after: After,
    },
    /// Loads or stores one lane of each register.
    Lane {
        loads: bool,
        size: u8,
        index: u8,
        parts: u8,
        rt: Register,
        rn: Register,
        after: After,
    },
    /// Loads one structure into all lanes.
    Replicate {
        full: bool,
        size: u8,
        parts: u8,
        rt: Register,
        rn: Register,
        after: After,
    },
    FloatConstant {
        size: FloatSize,
        rd: Register,
        bits: u64,
    },
    FloatUnary {
        size: FloatSize,
        kind: FloatUnary,
        rd: Register,
        rn: Register,
    },
    FloatConvert {
        from: FloatSize,
        to: FloatSize,
        rd: Register,
        rn: Register,
    },
    FloatBinary {
        size: FloatSize,
        kind: FloatBinary,
        rd: Register,
        rn: Register,
        rm: Register,
    },
    /// Multiplies and adds with one rounding.
    FloatFused {
        size: FloatSize,
        negates_product: bool,
        negates_sum: bool,
        rd: Register,
        rn: Register,
        rm: Register,
        ra: Register,
    },
    /// Compares with a register, or with zero.
    FloatCompare {
        size: FloatSize,
        rn: Register,
        rm: Option<Register>,
    },
    FloatCompareIf {
        size: FloatSize,
        rn: Register,
        rm: Register,
        condition: Condition,
        otherwise: u8,
    },
    FloatSelect {
        size: FloatSize,
        rd: Register,
        rn: Register,
        rm: Register,
        condition: Condition,
    },
    /// Into a general register, times two to the power of `fraction`.
    FloatToInteger {
        size: FloatSize,
        wide: bool,
        is_signed: bool,
        rounding: Rounding,
        fraction: u8,
        rd: Register,
        rn: Register,
    },
    IntegerToFloat {
        size: FloatSize,
        wide: bool,
        is_signed: bool,
        fraction: u8,
        rd: Register,
        rn: Register,
    },
    /// Moves bits between a general register and a half of a vector.
    MoveToVector {
        size: u8,
        high: bool,
        rd: Register,
        rn: Register,
    },
    MoveFromVector {
        size: u8,
        high: bool,
        rd: Register,
        rn: Register,
    },
    Vector(Vector),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Vector {
    pub kind: VectorKind,
    pub size: u8,
    pub width: Width,
    pub rd: Register,
    pub rn: Register,
    pub rm: Register,
    pub number: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Width {
    Scalar,
    Half,
    Full,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Logic {
    And,
    Or,
    Xor,
    AndSettingFlags,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoveWide {
    Inverted,
    Zeroing,
    Keeping,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BitField {
    Signed,
    Inserting,
    Unsigned,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shift {
    pub kind: ShiftKind,
    pub amount: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShiftKind {
    Left,
    Right,
    Arithmetic,
    Rotate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Extend {
    pub size: u8,
    pub is_signed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadExtend {
    Zero,
    SignToWord,
    SignToWhole,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operand {
    Register(Register),
    Constant(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Offset {
        rn: Register,
        offset: i64,
    },
    Before {
        rn: Register,
        offset: i64,
    },
    After {
        rn: Register,
        offset: i64,
    },
    Indexed {
        rn: Register,
        rm: Register,
        extend: Extend,
        shift: u8,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum After {
    Stays,
    Moves(u8),
    MovesBy(Register),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unary {
    ReverseBits,
    ReverseBytes(u8),
    LeadingZeros,
    LeadingSigns,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Binary {
    DivideUnsigned,
    DivideSigned,
    ShiftLeft,
    ShiftRight,
    ShiftArithmetic,
    Rotate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Atomic {
    Add,
    Clear,
    Xor,
    Set,
    MaxSigned,
    MinSigned,
    MaxUnsigned,
    MinUnsigned,
    Swap,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloatSize {
    Half,
    Single,
    Double,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloatUnary {
    Move,
    Absolute,
    Negate,
    SquareRoot,
    Round(Rounding),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloatBinary {
    Multiply,
    Divide,
    Add,
    Subtract,
    Max,
    Min,
    MaxNumber,
    MinNumber,
    NegateMultiply,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rounding {
    Nearest,
    Up,
    Down,
    TowardZero,
    Away,
    Current,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Condition {
    Equal,
    NotEqual,
    CarrySet,
    CarryClear,
    Negative,
    Positive,
    Overflow,
    NoOverflow,
    Higher,
    LowerOrSame,
    GreaterOrEqual,
    Less,
    Greater,
    LessOrEqual,
    Always,
    AlwaysToo,
}

impl Condition {
    #[must_use]
    pub const fn from_bits(bits: u32) -> Self {
        use Condition::{
            Always, AlwaysToo, CarryClear, CarrySet, Equal, Greater, GreaterOrEqual, Higher, Less,
            LessOrEqual, LowerOrSame, Negative, NoOverflow, NotEqual, Overflow, Positive,
        };
        const ALL: [Condition; 16] = [
            Equal,
            NotEqual,
            CarrySet,
            CarryClear,
            Negative,
            Positive,
            Overflow,
            NoOverflow,
            Higher,
            LowerOrSame,
            GreaterOrEqual,
            Less,
            Greater,
            LessOrEqual,
            Always,
            AlwaysToo,
        ];
        ALL[(bits & 15) as usize]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VectorKind {
    And,
    AndNot,
    Or,
    OrNot,
    Xor,
    SelectByResult,
    InsertIfTrue,
    InsertIfFalse,
    Add,
    Subtract,
    Multiply,
    MultiplyAdd,
    MultiplySubtract,
    MultiplyPolynomial,
    AddHalving {
        signed: bool,
        rounds: bool,
    },
    SubtractHalving {
        signed: bool,
    },
    AddSaturating {
        signed: bool,
    },
    SubtractSaturating {
        signed: bool,
    },
    Greater {
        signed: bool,
    },
    GreaterOrEqual {
        signed: bool,
    },
    Equal,
    Test,
    Shift {
        signed: bool,
        rounds: bool,
        saturates: bool,
    },
    Max {
        signed: bool,
    },
    Min {
        signed: bool,
    },
    Difference {
        signed: bool,
        accumulates: bool,
    },
    MultiplyDoublingHigh {
        rounds: bool,
    },
    AddPairs,
    MaxPairs {
        signed: bool,
    },
    MinPairs {
        signed: bool,
    },
    DotProduct {
        signed: bool,
    },
    MultiplyDoublingHighAccumulate {
        subtracts: bool,
    },
    FloatAdd,
    FloatSubtract,
    FloatMultiply,
    FloatMultiplyExtended,
    FloatDivide,
    FloatMultiplyAdd,
    FloatMultiplySubtract,
    FloatMax,
    FloatMin,
    FloatMaxNumber,
    FloatMinNumber,
    FloatDifference,
    FloatEqual,
    FloatGreater,
    FloatGreaterOrEqual,
    FloatAbsoluteGreater,
    FloatAbsoluteGreaterOrEqual,
    FloatReciprocalStep,
    FloatReciprocalRootStep,
    FloatAddPairs,
    FloatMaxPairs,
    FloatMinPairs,
    FloatMaxNumberPairs,
    FloatMinNumberPairs,
    Reverse(u8),
    ReverseBits,
    Count,
    Not,
    LeadingZeros,
    LeadingSigns,
    Absolute {
        saturates: bool,
    },
    Negate {
        saturates: bool,
    },
    AddPairsLong {
        signed: bool,
        accumulates: bool,
    },
    AddOtherSign {
        signed: bool,
    },
    GreaterThanZero,
    GreaterOrEqualZero,
    EqualZero,
    LessOrEqualZero,
    LessThanZero,
    FloatGreaterThanZero,
    FloatGreaterOrEqualZero,
    FloatEqualZero,
    FloatLessOrEqualZero,
    FloatLessThanZero,
    FloatAbsolute,
    FloatNegate,
    FloatSquareRoot,
    FloatRound(Rounding),
    FloatToInteger {
        signed: bool,
        rounding: Rounding,
    },
    IntegerToFloat {
        signed: bool,
    },
    FloatReciprocalEstimate,
    FloatReciprocalRootEstimate,
    FloatReciprocalExponent,
    ReciprocalEstimate,
    ReciprocalRootEstimate,
    Narrow,
    NarrowSaturating {
        signed: bool,
    },
    NarrowLosingSign,
    FloatNarrow {
        to_odd: bool,
    },
    FloatWiden,
    ShiftLeftLongBySize,
    AddLong {
        signed: bool,
    },
    AddWide {
        signed: bool,
    },
    SubtractLong {
        signed: bool,
    },
    SubtractWide {
        signed: bool,
    },
    AddHigh {
        rounds: bool,
    },
    SubtractHigh {
        rounds: bool,
    },
    DifferenceLong {
        signed: bool,
        accumulates: bool,
    },
    MultiplyLong {
        signed: bool,
    },
    MultiplyAddLong {
        signed: bool,
    },
    MultiplySubtractLong {
        signed: bool,
    },
    MultiplyDoublingLong,
    MultiplyDoublingAddLong,
    MultiplyDoublingSubtractLong,
    MultiplyPolynomialLong,
    AddAcross,
    AddAcrossLong {
        signed: bool,
    },
    MaxAcross {
        signed: bool,
    },
    MinAcross {
        signed: bool,
    },
    FloatMaxAcross,
    FloatMinAcross,
    FloatMaxNumberAcross,
    FloatMinNumberAcross,
    ByLane(ByLane),
    ShiftLeft,
    ShiftLeftInserting,
    ShiftLeftSaturating {
        signed: bool,
    },
    ShiftLeftLosingSign,
    ShiftLeftLong {
        signed: bool,
    },
    ShiftRight {
        signed: bool,
        rounds: bool,
        accumulates: bool,
    },
    ShiftRightInserting,
    ShiftRightNarrow {
        rounds: bool,
    },
    ShiftRightNarrowSaturating {
        signed: bool,
        rounds: bool,
    },
    ShiftRightNarrowLosingSign {
        rounds: bool,
    },
    FixedToFloat {
        signed: bool,
    },
    FloatToFixed {
        signed: bool,
    },
    CopyLane,
    CopyGeneral,
    InsertGeneral,
    InsertLane,
    MoveToGeneral {
        signed: bool,
    },
    Constant,
    ConstantOr,
    ConstantAndNot,
    ZipLow,
    ZipHigh,
    UnzipEven,
    UnzipOdd,
    TransposeEven,
    TransposeOdd,
    ExtractBytes,
    Lookup {
        keeps: bool,
    },
    AesEncrypt,
    AesDecrypt,
    AesMixColumns,
    AesInverseMixColumns,
    Sha1Choose,
    Sha1Parity,
    Sha1Majority,
    Sha1Schedule0,
    Sha1Hash,
    Sha1Schedule1,
    Sha256Hash,
    Sha256Hash2,
    Sha256Schedule1,
    Sha256Schedule0,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ByLane {
    Multiply,
    MultiplyAdd,
    MultiplySubtract,
    MultiplyLong { signed: bool },
    MultiplyAddLong { signed: bool },
    MultiplySubtractLong { signed: bool },
    MultiplyDoublingLong,
    MultiplyDoublingAddLong,
    MultiplyDoublingSubtractLong,
    MultiplyDoublingHigh { rounds: bool },
    MultiplyDoublingHighAccumulate { subtracts: bool },
    DotProduct { signed: bool },
    FloatMultiply,
    FloatMultiplyExtended,
    FloatMultiplyAdd,
    FloatMultiplySubtract,
}

impl Op {
    pub(crate) const fn has_place(&self) -> bool {
        matches!(
            self,
            Self::Load { .. }
                | Self::Store { .. }
                | Self::StoreRelease { .. }
                | Self::LoadPair { .. }
                | Self::StorePair { .. }
                | Self::LoadVector { .. }
                | Self::StoreVector { .. }
                | Self::LoadVectorPair { .. }
                | Self::StoreVectorPair { .. }
        )
    }
}
