#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RouteParseError {
    Unsupported,
    MalformedArguments,
}

pub type RouteResult<R> = Result<R, RouteParseError>;

/// 不正な引数も、応答方法や照合順を保つために操作先へ渡す。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RouteInput<T> {
    Valid(T),
    Malformed { raw: String },
}

impl<T> RouteInput<T> {
    pub fn parse(raw: &str, parse: impl FnOnce(&str) -> Option<T>) -> Self {
        match parse(raw) {
            Some(value) => Self::Valid(value),
            None => Self::Malformed { raw: raw.into() },
        }
    }

    pub fn as_option(&self) -> Option<&T> {
        match self {
            Self::Valid(value) => Some(value),
            Self::Malformed { .. } => None,
        }
    }

    /// 識別子に書く文字列。読めなかった値は、元の入力のまま返す。
    pub fn raw<'a>(&'a self, text: impl Fn(&'a T) -> &'a str) -> &'a str {
        match self {
            Self::Valid(value) => text(value),
            Self::Malformed { raw } => raw,
        }
    }

    pub fn into_result(self) -> RouteResult<T> {
        match self {
            Self::Valid(value) => Ok(value),
            Self::Malformed { .. } => Err(RouteParseError::MalformedArguments),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RouteInteractionKind {
    MessageComponent,
    ModalSubmit,
}

impl RouteInteractionKind {
    pub fn parse(kind: u64) -> RouteResult<Self> {
        match kind {
            3 => Ok(Self::MessageComponent),
            5 => Ok(Self::ModalSubmit),
            _unsupported => Err(RouteParseError::Unsupported),
        }
    }
}

/// 保存した内容を読まないメニュー（`v1:n:`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuRoute {
    Home,
    Account,
    Temporary,
}

impl MenuRoute {
    pub fn parse(id: &str) -> Option<Self> {
        match id {
            "v1:n:home" => Some(Self::Home),
            "v1:n:account" => Some(Self::Account),
            "v1:n:temporary" => Some(Self::Temporary),
            _other => None,
        }
    }

    pub fn custom_id(self) -> String {
        match self {
            Self::Home => "v1:n:home",
            Self::Account => "v1:n:account",
            Self::Temporary => "v1:n:temporary",
        }
        .into()
    }
}
