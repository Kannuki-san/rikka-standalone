use rikka_android_binder::{Binder, Caller, Result};
use rikka_android_codec_params::{Param, params};
use rikka_android_interfaces::android::hardware::media::c2::i_configurable::{
    ConfigResult, QueryResult, QuerySupportedValuesResult,
};
use rikka_android_interfaces::android::hardware::media::c2::{
    FieldSupportedValuesQuery, IComponentInterface, IConfigurable, IConfigurableProxy,
    IConfigurableServer, ParamDescriptor, Params,
};

use crate::store::VERSION;

#[derive(Clone, Debug)]
pub(crate) struct Settings {
    name: String,
    inner: IConfigurableProxy,
}

impl Settings {
    pub(crate) fn new(name: &str, inner: Binder) -> Self {
        Self {
            name: name.to_owned(),
            inner: IConfigurableProxy(inner),
        }
    }

    pub(crate) fn served(&self) -> Binder {
        Binder::new(IConfigurableServer(self.clone()))
    }

    pub(crate) fn get(&self, index: u32) -> Option<Param> {
        let answer = self.inner.query(&vec![index as i32], &true).ok()??;
        let found = params(&answer.params?.params?);
        found.into_iter().find(|param| param.index == index)
    }

    pub(crate) fn set(&self, all: &[Param]) {
        let wanted = Params {
            params: Some(Param::blob(all)),
        };
        if let Err(error) = self.inner.config(&Some(wanted), &true) {
            tracing::warn!(%error, self.name, "failed to note what a stream is like");
        }
    }
}

impl IConfigurable for Settings {
    const INTERFACE_VERSION: i32 = VERSION;

    fn config(
        &self,
        _: Caller,
        wanted: Option<Params>,
        may_block: bool,
    ) -> Result<Option<ConfigResult>> {
        self.inner.config(&wanted, &may_block)
    }

    fn get_id(&self, _: Caller) -> Result<i32> {
        self.inner.get_id()
    }

    fn get_name(&self, _: Caller) -> Result<Option<String>> {
        Ok(Some(self.name.clone()))
    }

    fn query(&self, _: Caller, indices: Vec<i32>, may_block: bool) -> Result<Option<QueryResult>> {
        self.inner.query(&indices, &may_block)
    }

    fn query_supported_params(
        &self,
        _: Caller,
        start: i32,
        count: i32,
    ) -> Result<Vec<ParamDescriptor>> {
        self.inner.query_supported_params(&start, &count)
    }

    fn query_supported_values(
        &self,
        _: Caller,
        fields: Vec<FieldSupportedValuesQuery>,
        may_block: bool,
    ) -> Result<Option<QuerySupportedValuesResult>> {
        self.inner.query_supported_values(&fields, &may_block)
    }
}

pub(crate) struct Interface(pub(crate) Settings);

impl IComponentInterface for Interface {
    const INTERFACE_VERSION: i32 = VERSION;

    fn get_configurable(&self, _: Caller) -> Result<Option<Binder>> {
        Ok(Some(self.0.served()))
    }
}

pub(crate) struct NothingToSet(pub(crate) i64);

impl IConfigurable for NothingToSet {
    const INTERFACE_VERSION: i32 = VERSION;

    fn config(&self, _: Caller, _: Option<Params>, _: bool) -> Result<Option<ConfigResult>> {
        Ok(Some(ConfigResult {
            params: Some(no_params()),
            failures: Vec::new(),
            status: Some(Default::default()),
        }))
    }

    fn get_name(&self, _: Caller) -> Result<Option<String>> {
        Ok(Some(format!("C2BlockPool:{}", self.0)))
    }

    fn query(&self, _: Caller, _: Vec<i32>, _: bool) -> Result<Option<QueryResult>> {
        Ok(Some(QueryResult {
            params: Some(no_params()),
            status: Some(Default::default()),
        }))
    }

    fn query_supported_values(
        &self,
        _: Caller,
        _: Vec<FieldSupportedValuesQuery>,
        _: bool,
    ) -> Result<Option<QuerySupportedValuesResult>> {
        Ok(Some(QuerySupportedValuesResult {
            values: Vec::new(),
            status: Some(Default::default()),
        }))
    }
}

pub(crate) fn no_params() -> Params {
    Params {
        params: Some(Vec::new()),
    }
}
